//! The plain copies and what host memory says of itself, on the real device; and what a
//! polled stream's marker means when `next` hands it back: every piece of work queued before
//! it is done, so a copy into pinned memory queued before it is there to read.
//!
//! No module is loaded and no kernel is launched. Where the library or a device is absent,
//! the test says so and passes.

use core::ffi::{CStr, c_char, c_uint, c_void};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use devlib::LoadError;
use devlib::lease::{Polled, SharedLeases};
use devlib::test_util::absent;
use devlib_cuda::{Stream, abi};
use worldports_host::Host;

#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:copies" = devlib::Version::number(10000)))]
struct Copies {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceGetName: _,
    cuCtxCreate_v2: _,
    cuCtxDestroy_v2: _,
    cuMemAlloc_v2: _,
    cuMemFree_v2: _,
    cuMemHostAlloc: _,
    cuMemHostGetFlags: _,
    cuMemFreeHost: _,
    cuMemcpyHtoD_v2: _,
    cuMemcpyDtoD_v2: _,
    cuMemcpyDtoHAsync_v2: _,
    cuStreamCreate: _,
    cuStreamDestroy_v2: _,
    cuStreamSynchronize: _,
    cuLaunchHostFunc: _,
    cuStreamAddCallback: _,
}

const OK: abi::CUresult = abi::CUresult::SUCCESS;

/// How many bytes each copy moves.
const BYTES: usize = 1 << 20;

#[test]
fn copies_reach_pinned_memory_before_the_marker_queued_after_them_comes_back() {
    static MARKERS: LazyLock<SharedLeases<u32, 4, abi::CUresult>> =
        LazyLock::new(SharedLeases::new);
    let gpu = match Copies::resolve(&Host) {
        Ok(gpu) => gpu,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libcuda.so.1 is not installed");
        }
        Err(other) => panic!("libcuda is installed and did not resolve: {other}"),
    };
    // SAFETY: `cuInit` takes 0.
    assert_eq!(unsafe { gpu.cuInit(0) }, OK);
    let mut device = abi::CUdevice::INVALID;
    // SAFETY: `device` is valid for the write.
    if unsafe { gpu.cuDeviceGet(&raw mut device, 0) } != OK {
        return absent("the driver lists no device");
    }
    let mut name = [0 as c_char; 128];
    // SAFETY: `name` is valid for a write of its length.
    let named = unsafe { gpu.cuDeviceGetName(name.as_mut_ptr(), 128, device) };
    assert_eq!(named, OK);
    // SAFETY: the driver wrote a C string of at most 128 bytes.
    let name = unsafe { CStr::from_ptr(name.as_ptr()) };
    assert!(!name.is_empty());
    let mut context: abi::CUcontext = core::ptr::null_mut();
    // SAFETY: `context` is valid for the write; the context is destroyed once, below.
    let created = unsafe { gpu.cuCtxCreate_v2(&raw mut context, 0, device) };
    assert_eq!(created, OK);

    // Pinned memory says how it was allocated; memory that is not pinned is refused.
    let mut pinned: *mut c_void = core::ptr::null_mut();
    // SAFETY: `pinned` is valid for the write; the memory is freed once, below.
    assert_eq!(unsafe { gpu.cuMemHostAlloc(&raw mut pinned, BYTES, 0) }, OK);
    let mut flags: c_uint = u32::MAX;
    // SAFETY: `flags` is valid for the write, and `pinned` is the driver's.
    assert_eq!(unsafe { gpu.cuMemHostGetFlags(&raw mut flags, pinned) }, OK);
    assert_ne!(flags, u32::MAX, "the flags were stored");
    let mut source: Vec<u8> = (0..BYTES).map(|i| (i % 251).to_le_bytes()[0]).collect();
    // SAFETY: as above; the vector is no memory of the driver's.
    let pageable = unsafe { gpu.cuMemHostGetFlags(&raw mut flags, source.as_mut_ptr().cast()) };
    assert_ne!(pageable, OK);

    // Host to the device, then from one place of the device to another.
    let (mut first, mut second) = (abi::CUdeviceptr::default(), abi::CUdeviceptr::default());
    // SAFETY: (both) each is valid for the write; each is freed once, below.
    assert_eq!(unsafe { gpu.cuMemAlloc_v2(&raw mut first, BYTES) }, OK);
    // SAFETY: as above.
    assert_eq!(unsafe { gpu.cuMemAlloc_v2(&raw mut second, BYTES) }, OK);
    // SAFETY: `source` holds `BYTES` bytes, and `first` as many.
    let copied = unsafe { gpu.cuMemcpyHtoD_v2(first, source.as_ptr().cast(), BYTES) };
    assert_eq!(copied, OK);
    // SAFETY: both hold `BYTES` bytes; work queued after it on a blocking stream sees it done.
    assert_eq!(unsafe { gpu.cuMemcpyDtoD_v2(second, first, BYTES) }, OK);

    // A copy back into pinned memory, queued, and a marker behind it: when the marker comes
    // back from `next`, the copy is done, and the bytes are there with no synchronize.
    // SAFETY: the context made above is current on this thread until it is destroyed.
    let mut stream: Stream<Host, u32, Polled, 4> =
        unsafe { Stream::polled(&gpu, 0, &MARKERS) }.expect("a stream");
    // SAFETY: `pinned` holds `BYTES` bytes and stays until the stream has run the copy;
    // `second` holds as many.
    let queued = unsafe { gpu.cuMemcpyDtoHAsync_v2(pinned, second, BYTES, stream.as_raw()) };
    assert_eq!(queued, OK);
    // SAFETY: the stream's context is current.
    unsafe { stream.host(&gpu, 7) }.expect("queued");
    let until = Instant::now() + Duration::from_secs(20);
    let marker = loop {
        if let Some(back) = stream.next() {
            break back;
        }
        assert!(Instant::now() < until, "the marker came back");
        std::thread::yield_now();
    };
    assert_eq!(marker, (7, OK));
    // SAFETY: the copy that wrote these bytes is done, which the marker says; nothing else
    // writes them.
    let landed = unsafe { core::slice::from_raw_parts(pinned.cast::<u8>(), BYTES) };
    assert!(
        landed == source.as_slice(),
        "every byte of the copy is there"
    );
    drop(stream);

    // SAFETY: (each) made above, used by no work still queued, and not used again.
    assert_eq!(unsafe { gpu.cuMemFree_v2(first) }, OK);
    // SAFETY: as above.
    assert_eq!(unsafe { gpu.cuMemFree_v2(second) }, OK);
    // SAFETY: as above.
    assert_eq!(unsafe { gpu.cuMemFreeHost(pinned) }, OK);
    // SAFETY: the context came from the call above, everything made in it is gone.
    assert_eq!(unsafe { gpu.always().cuCtxDestroy_v2(context) }, OK);
    eprintln!(
        "copies: {} MiB through {name:?}, read back after the marker",
        BYTES >> 20
    );
}
