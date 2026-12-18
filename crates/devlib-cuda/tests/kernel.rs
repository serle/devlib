//! A kernel on the real device: a module is loaded, one kernel is launched to store a value
//! into mapped host memory, the stream writes a completion word after it, and a host function
//! runs after that. The wait is a loop with a deadline that looks at the stream, where "not
//! yet" is told as no failure. A refused launch launches nothing.
//!
//! This loads code onto the device and runs it, so it is built only with the `test_hw`
//! feature, and run only where somebody asks for it.

#![cfg(feature = "test_hw")]

use core::ffi::{CStr, c_void};
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use devlib::LoadError;
use devlib::test_util::{Seen, Watch, absent};
use devlib_cuda::{abi, cuLaunchKernel, cuStreamQuery};
use worldports::{Call, World};
use worldports_host::observed;

/// One kernel, `store(out, value)`, which stores the 64-bit `value` at `out`.
const MODULE: &CStr = c"
.version 6.4
.target sm_52
.address_size 64

.visible .entry store(.param .u64 out, .param .u64 value)
{
    .reg .b64 %rd<3>;
    ld.param.u64 %rd1, [out];
    ld.param.u64 %rd2, [value];
    st.global.u64 [%rd1], %rd2;
    ret;
}
";

#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:kernel" = devlib::Version::number(11070)))]
struct Kernel {
    cuInit: _,
    cuDeviceGet: _,
    cuCtxCreate_v2: _,
    cuCtxDestroy_v2: _,
    cuModuleLoadData: _,
    cuModuleGetFunction: _,
    cuModuleUnload: _,
    cuMemHostAlloc: _,
    cuMemHostGetDevicePointer_v2: _,
    cuMemFreeHost: _,
    cuStreamCreate: _,
    cuStreamQuery: _,
    cuStreamSynchronize: _,
    cuStreamDestroy_v2: _,
    cuStreamWriteValue64_v2: _,
    cuLaunchKernel: _,
    cuLaunchHostFunc: _,
}

type Bound<W> = devlib_cuda::Bound<W, &'static Kernel>;

const OK: abi::CUresult = abi::CUresult::SUCCESS;

/// How often the host function ran.
static RAN: AtomicU32 = AtomicU32::new(0);

/// The host function: takes back the box it was handed, and counts.
unsafe extern "C" fn ran(state: *mut c_void) {
    // SAFETY: `state` is the box `everything_in_a_context` handed over, and nobody else has it.
    let add = unsafe { Box::from_raw(state.cast::<u32>()) };
    RAN.fetch_add(*add, Ordering::Release);
}

/// What the test makes in its context, unmade by `undo`.
struct Made {
    module: abi::CUmodule,
    page: *mut c_void,
    stream: abi::CUstream,
}

/// The two 64-bit words at the start of the mapped page.
///
/// # Safety
///
/// `page` is live host memory of at least 16 bytes, aligned for a `u64`.
unsafe fn words<'a>(page: *mut c_void) -> [&'a AtomicU64; 2] {
    let first = page.cast::<u64>();
    // SAFETY: the caller's contract: the second word is in the page.
    let second = unsafe { first.add(1) };
    // SAFETY: the caller's contract; the device writes the word, so it is read as an atomic.
    let first = unsafe { AtomicU64::from_ptr(first) };
    // SAFETY: as above.
    let second = unsafe { AtomicU64::from_ptr(second) };
    [first, second]
}

/// Launches the kernel, has the stream write the completion word, and waits for it.
fn launch_and_wait<W: World>(gpu: &Bound<W>, made: &Made, function: abi::CUfunction) {
    let mut mapped_at: abi::CUdeviceptr = 0;
    // SAFETY: `mapped_at` is valid for the write, and the page was allocated with `DEVICEMAP`.
    let mapped = unsafe { gpu.cuMemHostGetDevicePointer_v2(&raw mut mapped_at, made.page, 0) };
    assert_eq!(mapped, OK);
    // SAFETY: the page is 4096 bytes of pinned host memory.
    let [stored, done] = unsafe { words(made.page) };
    let (mut out, mut value): (abi::CUdeviceptr, u64) = (mapped_at, 42);
    let mut params = [(&raw mut out).cast::<c_void>(), (&raw mut value).cast()];
    // SAFETY: the function is `store`, whose two parameters `params` points to; the page it
    // stores to lives until the stream is destroyed. The arguments are copied before the call
    // returns.
    let launched = unsafe {
        gpu.cuLaunchKernel(
            function,
            1,
            1,
            1,
            1,
            1,
            1,
            0,
            made.stream,
            params.as_mut_ptr(),
            core::ptr::null_mut(),
        )
    };
    assert_eq!(launched, OK);
    // SAFETY: the stream is live, and the word is in the mapped page.
    let queued = unsafe { gpu.cuStreamWriteValue64_v2(made.stream, mapped_at + 8, 7, 0) };
    assert_eq!(queued, OK);
    // Never wait without a deadline, and look at the stream: an error of earlier work shows
    // there.
    let deadline = Instant::now() + Duration::from_secs(10);
    while done.load(Ordering::Acquire) != 7 {
        // SAFETY: the stream is live.
        let looked = unsafe { gpu.cuStreamQuery(made.stream) };
        assert!(
            looked == OK || looked == abi::CUresult::NOT_READY,
            "the stream answered {looked}"
        );
        assert!(Instant::now() < deadline, "the completion word never came");
    }
    assert_eq!(
        stored.load(Ordering::Acquire),
        42,
        "the word is written after the kernel's output"
    );

    // A refused launch is an answer and nothing else: the kernel does not run.
    stored.store(0, Ordering::Release);
    // SAFETY: as the launch above.
    let refused = unsafe {
        gpu.cuLaunchKernel(
            function,
            1,
            1,
            1,
            1,
            1,
            1,
            0,
            made.stream,
            params.as_mut_ptr(),
            core::ptr::null_mut(),
        )
    };
    assert_eq!(refused, abi::CUresult::LAUNCH_OUT_OF_RESOURCES);
    // SAFETY: the stream is live.
    let emptied = unsafe { gpu.cuStreamSynchronize(made.stream) };
    assert_eq!(emptied, OK);
    assert_eq!(stored.load(Ordering::Acquire), 0, "nothing was launched");
}

/// Hands a box to a host function: raw first, and taken back only on an answer that says the
/// driver did not take it.
fn a_host_function<W: World>(gpu: &Bound<W>, stream: abi::CUstream) {
    let state = Box::into_raw(Box::new(5_u32));
    // SAFETY: the stream is live, and `ran` frees `state` exactly once, when the stream
    // reaches it.
    let queued = unsafe { gpu.cuLaunchHostFunc(stream, Some(ran), state.cast()) };
    if queued != OK {
        // SAFETY: the driver did not take the box, so it is still this function's.
        drop(unsafe { Box::from_raw(state) });
    }
    assert_eq!(queued, OK);
    // SAFETY: the stream is live.
    let emptied = unsafe { gpu.cuStreamSynchronize(stream) };
    assert_eq!(emptied, OK);
    assert_eq!(RAN.load(Ordering::Acquire), 5, "the host function ran once");
}

fn everything_in_a_context<W: World>(gpu: &Bound<W>, watch: &Watch) {
    let mut made = Made {
        module: core::ptr::null_mut(),
        page: core::ptr::null_mut(),
        stream: core::ptr::null_mut(),
    };
    // SAFETY: `module` is valid for the write, and the image is PTX text ending in a NUL.
    let loaded = unsafe { gpu.cuModuleLoadData(&raw mut made.module, MODULE.as_ptr().cast()) };
    assert_eq!(loaded, OK);
    let mut function: abi::CUfunction = core::ptr::null_mut();
    // SAFETY: `function` is valid for the write, the module is loaded, and the name is a C
    // string.
    let found =
        unsafe { gpu.cuModuleGetFunction(&raw mut function, made.module, c"store".as_ptr()) };
    assert_eq!(found, OK);
    let devicemap = abi::MemHostAllocFlags::DEVICEMAP.bits();
    // SAFETY: `page` is valid for the write; the memory is freed once, below.
    let allocated = unsafe { gpu.cuMemHostAlloc(&raw mut made.page, 4096, devicemap) };
    assert_eq!(allocated, OK);
    // SAFETY: the driver answered 4096 bytes of host memory.
    unsafe { made.page.cast::<u8>().write_bytes(0, 4096) };
    let non_blocking = abi::CUstream_flags::NON_BLOCKING.bits();
    // SAFETY: `stream` is valid for the write; the stream is destroyed once, below.
    let created = unsafe { gpu.cuStreamCreate(&raw mut made.stream, non_blocking) };
    assert_eq!(created, OK);

    // The first launch is made, and the observer refuses the second.
    watch.refuse_after(cuLaunchKernel::ENTRY, "LAUNCH_OUT_OF_RESOURCES", 1);
    launch_and_wait(gpu, &made, function);
    a_host_function(gpu, made.stream);

    // SAFETY: the stream is live and empty, and it is not used again.
    let destroyed = unsafe { gpu.always().cuStreamDestroy_v2(made.stream) };
    assert_eq!(destroyed, OK);
    // SAFETY: the page came from `cuMemHostAlloc`, no work names it, and it is not used again.
    let freed = unsafe { gpu.always().cuMemFreeHost(made.page) };
    assert_eq!(freed, OK);
    // SAFETY: the module is loaded, none of its kernels runs, and it is not used again.
    let unloaded = unsafe { gpu.always().cuModuleUnload(made.module) };
    assert_eq!(unloaded, OK);
}

#[test]
fn a_kernel_stores_its_value_before_the_stream_writes_the_completion_word() {
    let watch = Watch::family("cuda");
    let w = observed! { observer: watch.clone() };
    let gpu = match Kernel::resolve(&w) {
        Ok(gpu) => gpu,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libcuda.so.1 is not installed");
        }
        Err(other) => panic!("libcuda is installed and did not resolve: {other}"),
    };
    // SAFETY: `cuInit` takes 0.
    let started = unsafe { gpu.cuInit(0) };
    assert_eq!(started, OK);
    let mut device = abi::CUdevice::INVALID;
    // SAFETY: `device` is valid for the write.
    let got = unsafe { gpu.cuDeviceGet(&raw mut device, 0) };
    if got != OK {
        return absent("the driver lists no device");
    }
    let mut context: abi::CUcontext = core::ptr::null_mut();
    // SAFETY: `context` is valid for the write; the context is destroyed once, below.
    let created = unsafe { gpu.cuCtxCreate_v2(&raw mut context, 0, device) };
    assert_eq!(created, OK);
    everything_in_a_context(&gpu, &watch);
    // SAFETY: the context came from the call above, everything made in it is gone, and it is
    // not used again.
    let destroyed = unsafe { gpu.always().cuCtxDestroy_v2(context) };
    assert_eq!(destroyed, OK);

    // One launch made and one refused; and "not yet" was never told as a failure.
    let launches = watch.of(cuLaunchKernel::ENTRY);
    assert_eq!(
        (launches.entered, launches.succeeded, launches.refused),
        (2, 1, 1)
    );
    assert_eq!(watch.of(cuStreamQuery::ENTRY).failed, 0);
    assert_ne!(watch.of("cuda.cuLaunchHostFunc"), Seen::default());
    assert!(watch.sites().is_empty() && !watch.lines().is_empty());
}
