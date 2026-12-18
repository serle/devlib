//! Every entry a test may refuse, refused with each of its codes: the function is not called,
//! the code is the answer, and each out argument holds what the real function leaves after
//! that failure.
//!
//! The driver is never started here and no entry is ever called: a refused call does not reach
//! the library, so even a launch is only an answer. Where the library is absent, the test says
//! so and passes.

use core::ffi::c_void;
use core::ptr::{null, null_mut};

use devlib::test_util::{Seen, Watch, absent};
use devlib::{AsCode, LoadError};
use devlib_cuda::abi;
use worldports::{Call, LibraryCall};
use worldports_host::observed;

/// Every entry of the catalogue that lists a failure a test may ask for.
#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:refusals" = devlib::Version::number(12040)))]
struct Refusable {
    cuInit: _,
    cuDevicePrimaryCtxRetain: _,
    cuCtxCreate_v2: _,
    cuCtxEnablePeerAccess: _,
    cuMemAlloc_v2: _,
    cuMemAllocManaged: _,
    cuMemHostAlloc: _,
    cuMemHostRegister_v2: _,
    cuMemAddressReserve: _,
    cuMemCreate: _,
    cuMemMap: _,
    cuMemExportToShareableHandle: _,
    cuMemImportFromShareableHandle: _,
    cuMemGetHandleForAddressRange: _,
    cuStreamCreate: _,
    cuStreamCreateWithPriority: _,
    cuStreamWriteValue32_v2: _,
    cuStreamWriteValue64_v2: _,
    cuStreamWaitValue32_v2: _,
    cuStreamWaitValue64_v2: _,
    cuStreamBatchMemOp_v2: _,
    cuLaunchHostFunc: _,
    cuStreamAddCallback: _,
    cuEventCreate: _,
    cuModuleLoadData: _,
    cuModuleLoadDataEx: _,
    cuLibraryLoadData: _,
    cuLaunchKernel: _,
    cuLaunchKernelEx: _,
    cuLaunchCooperativeKernel: _,
    cuGraphExecUpdate_v2: _,
    cuGreenCtxCreate: _,
    cuImportExternalMemory: _,
    cuImportExternalSemaphore: _,
}

/// What an out argument holds before a call, so that a store through it shows.
const UNTOUCHED: u64 = 0x5a5a_5a5a_5a5a_5a5a;

/// An address no call is ever given a chance to read.
fn untouched<T>() -> *mut T {
    core::ptr::without_provenance_mut(usize::try_from(UNTOUCHED).expect("a 64-bit host"))
}

/// Refuses `$entry` with each of its codes in turn, calling it with `$arg`s each time, and
/// checks the answer, that the function was never called, and `$left` afterwards. Answers how
/// many codes that was.
macro_rules! refused {
    ($gpu:ident, $watch:ident, $entry:ident($($arg:expr),*), $left:expr) => {{
        let entry = <devlib_cuda::$entry as Call>::ENTRY;
        let codes = <devlib_cuda::$entry as LibraryCall>::CODES;
        assert!(!codes.is_empty(), "{entry} lists a failure to ask for");
        for (name, number) in codes {
            $watch.reset();
            $watch.refuse(entry, name);
            // SAFETY: the observer refuses this call, so the function is never called and no
            // argument is read; the one store a refusal makes is through a live local.
            let answer = unsafe { $gpu.$entry($($arg),*) };
            assert_eq!(
                answer,
                abi::CUresult::from_code(*number),
                "{entry} refused with {name}"
            );
            assert_eq!(answer.name(), Some(*name), "{entry}");
            assert_eq!(
                $watch.of(entry),
                Seen::REFUSED,
                "{entry}: told once, refused, and the function itself never called"
            );
            assert_eq!($watch.all().len(), 1, "{entry}: nothing else was called");
            assert!($left, "{entry} refused with {name}: what its out argument was left as");
        }
        codes.len()
    }};
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one line per refusable entry, and there are 34"
)]
fn every_refusable_entry_refused_answers_its_code_and_leaves_what_the_function_leaves() {
    let watch = Watch::family("cuda");
    let w = observed! { observer: watch.clone() };
    let gpu = match Refusable::resolve(&w) {
        Ok(gpu) => gpu,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libcuda.so.1 is not installed");
        }
        Err(LoadError::DriverTooOld { .. }) => {
            return absent("the driver is older than 12.4, the newest refusable entry");
        }
        Err(other) => panic!("libcuda is installed and did not resolve: {other}"),
    };
    // Binding asked the getter for the 34 entries and read the driver's version: nothing else.
    assert_eq!(watch.of("cuda.cuDriverGetVersion"), Seen::ONCE);
    assert_eq!(watch.of("cuda.cuGetProcAddress_v2").succeeded, 34);
    let device = abi::CUdevice(0);
    let stream: abi::CUstream = untouched();
    let function: abi::CUfunction = untouched();
    let mut refusals = 0;

    refusals += refused!(gpu, watch, cuInit(0), true);

    // Contexts: the out argument means nothing after a failure, and a refusal stores nothing.
    let mut context: abi::CUcontext = untouched();
    refusals += refused!(
        gpu,
        watch,
        cuDevicePrimaryCtxRetain(&raw mut context, device),
        context == untouched()
    );
    refusals += refused!(
        gpu,
        watch,
        cuCtxCreate_v2(&raw mut context, 0, device),
        context == untouched()
    );
    refusals += refused!(gpu, watch, cuCtxEnablePeerAccess(untouched(), 0), true);

    // The three allocations store 0, as the real ones do when they fail.
    let mut dptr: abi::CUdeviceptr = UNTOUCHED;
    refusals += refused!(gpu, watch, cuMemAlloc_v2(&raw mut dptr, 4096), dptr == 0);
    dptr = UNTOUCHED;
    refusals += refused!(
        gpu,
        watch,
        cuMemAllocManaged(&raw mut dptr, 4096, abi::CUmemAttach_flags::GLOBAL.bits()),
        dptr == 0
    );
    let mut host: *mut c_void = untouched();
    refusals += refused!(
        gpu,
        watch,
        cuMemHostAlloc(&raw mut host, 4096, 0),
        host.is_null()
    );
    refusals += refused!(gpu, watch, cuMemHostRegister_v2(untouched(), 4096, 0), true);

    // Memory by pieces.
    dptr = UNTOUCHED;
    refusals += refused!(
        gpu,
        watch,
        cuMemAddressReserve(&raw mut dptr, 1 << 21, 0, 0, 0),
        dptr == UNTOUCHED
    );
    let mut allocation: abi::CUmemGenericAllocationHandle = UNTOUCHED;
    let prop = abi::CUmemAllocationProp::default();
    refusals += refused!(
        gpu,
        watch,
        cuMemCreate(&raw mut allocation, 1 << 21, &raw const prop, 0),
        allocation == UNTOUCHED
    );
    refusals += refused!(
        gpu,
        watch,
        cuMemMap(UNTOUCHED, 1 << 21, 0, UNTOUCHED, 0),
        true
    );
    let mut descriptor: i32 = -77;
    let fd = abi::CUmemAllocationHandleType::POSIX_FILE_DESCRIPTOR;
    refusals += refused!(
        gpu,
        watch,
        cuMemExportToShareableHandle((&raw mut descriptor).cast(), UNTOUCHED, fd, 0),
        descriptor == -77
    );
    refusals += refused!(
        gpu,
        watch,
        cuMemImportFromShareableHandle(&raw mut allocation, untouched(), fd),
        allocation == UNTOUCHED
    );
    refusals += refused!(
        gpu,
        watch,
        cuMemGetHandleForAddressRange(
            (&raw mut descriptor).cast(),
            UNTOUCHED,
            1 << 21,
            abi::CUmemRangeHandleType::DMA_BUF_FD,
            0
        ),
        descriptor == -77
    );

    // Streams, and the work queued on them.
    let mut made: abi::CUstream = untouched();
    refusals += refused!(
        gpu,
        watch,
        cuStreamCreate(&raw mut made, 0),
        made == untouched()
    );
    refusals += refused!(
        gpu,
        watch,
        cuStreamCreateWithPriority(&raw mut made, 0, 0),
        made == untouched()
    );
    refusals += refused!(
        gpu,
        watch,
        cuStreamWriteValue32_v2(stream, UNTOUCHED, 7, 0),
        true
    );
    refusals += refused!(
        gpu,
        watch,
        cuStreamWriteValue64_v2(stream, UNTOUCHED, 7, 0),
        true
    );
    refusals += refused!(
        gpu,
        watch,
        cuStreamWaitValue32_v2(stream, UNTOUCHED, 7, 0),
        true
    );
    refusals += refused!(
        gpu,
        watch,
        cuStreamWaitValue64_v2(stream, UNTOUCHED, 7, 0),
        true
    );
    let mut operation = abi::CUstreamBatchMemOpParams::default();
    refusals += refused!(
        gpu,
        watch,
        cuStreamBatchMemOp_v2(stream, 1, &raw mut operation, 0),
        // SAFETY: every member of the union is plain data, and `pad` covers all of it.
        unsafe { operation.pad } == [0; 6]
    );
    // What the program hands over is still the program's after a refusal: the library never
    // saw it.
    refusals += refused!(
        gpu,
        watch,
        cuLaunchHostFunc(stream, None, untouched()),
        true
    );
    refusals += refused!(
        gpu,
        watch,
        cuStreamAddCallback(stream, None, untouched(), 0),
        true
    );
    let mut event: abi::CUevent = untouched();
    refusals += refused!(
        gpu,
        watch,
        cuEventCreate(&raw mut event, 0),
        event == untouched()
    );

    // Modules and launches: refused, so nothing is loaded and nothing is launched.
    let mut module: abi::CUmodule = untouched();
    refusals += refused!(
        gpu,
        watch,
        cuModuleLoadData(&raw mut module, null()),
        module == untouched()
    );
    refusals += refused!(
        gpu,
        watch,
        cuModuleLoadDataEx(&raw mut module, null(), 0, null_mut(), null_mut()),
        module == untouched()
    );
    let mut library: abi::CUlibrary = untouched();
    refusals += refused!(
        gpu,
        watch,
        cuLibraryLoadData(
            &raw mut library,
            null(),
            null_mut(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            0
        ),
        library == untouched()
    );
    refusals += refused!(
        gpu,
        watch,
        cuLaunchKernel(
            function,
            1,
            1,
            1,
            1,
            1,
            1,
            0,
            stream,
            null_mut(),
            null_mut()
        ),
        true
    );
    let config = abi::CUlaunchConfig::default();
    refusals += refused!(
        gpu,
        watch,
        cuLaunchKernelEx(&raw const config, function, null_mut(), null_mut()),
        true
    );
    refusals += refused!(
        gpu,
        watch,
        cuLaunchCooperativeKernel(function, 1, 1, 1, 1, 1, 1, 0, stream, null_mut()),
        true
    );
    let mut info = abi::CUgraphExecUpdateResultInfo::default();
    refusals += refused!(
        gpu,
        watch,
        cuGraphExecUpdate_v2(untouched(), untouched(), &raw mut info),
        info.result == abi::CUgraphExecUpdateResult::SUCCESS && info.errorNode.is_null()
    );
    let mut green: abi::CUgreenCtx = untouched();
    refusals += refused!(
        gpu,
        watch,
        cuGreenCtxCreate(&raw mut green, untouched(), device, 0),
        green == untouched()
    );

    // Imports from another library.
    let mut memory: abi::CUexternalMemory = untouched();
    let memory_desc = abi::CUDA_EXTERNAL_MEMORY_HANDLE_DESC::default();
    refusals += refused!(
        gpu,
        watch,
        cuImportExternalMemory(&raw mut memory, &raw const memory_desc),
        memory == untouched()
    );
    let mut semaphore: abi::CUexternalSemaphore = untouched();
    let semaphore_desc = abi::CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC::default();
    refusals += refused!(
        gpu,
        watch,
        cuImportExternalSemaphore(&raw mut semaphore, &raw const semaphore_desc),
        semaphore == untouched()
    );

    assert_eq!(refusals, 42, "34 entries, eight of them with two codes");
    // A refused call is still shown to the observer with its arguments, and none was labelled.
    // The line has the integers and the raw pointers. An argument whose type is a name of the
    // library's own (the function, the stream) is not in it; the stream is the call's handle.
    let lines = watch.lines();
    let launch = "cuda.cuLaunchKernel gridDimX=1 gridDimY=1 gridDimZ=1 blockDimX=1 blockDimY=1 \
                  blockDimZ=1 sharedMemBytes=0 kernelParams=0x0 extra=0x0";
    assert!(lines.iter().any(|l| l == launch), "{lines:?}");
    assert!(watch.sites().is_empty());
}

/// A call that hands the caller something to give back can never be made and then reported
/// as failed: its row must say so, and nothing else stops an observer from asking for that.
#[test]
fn every_row_that_makes_a_handle_moves_ownership() {
    // What a function of this library stores through an argument when it has made something.
    const MADE: &[&str] = &[
        "*mut CUcontext",
        "*mut CUstream",
        "*mut CUevent",
        "*mut CUmodule",
        "*mut CUlibrary",
        "*mut CUgraph",
        "*mut CUgraphExec",
        "*mut CUgreenCtx",
        "*mut CUexternalMemory",
        "*mut CUexternalSemaphore",
        "*mut CUdeviceptr",
        "*mut CUmemGenericAllocationHandle",
        "*mut CUdevResourceDesc",
    ];
    // The four that store a handle something else owns: nothing is made, nothing to give back.
    const READS: &[&str] = &[
        "cuCtxGetCurrent",
        "cuCtxFromGreenCtx",
        "cuMemHostGetDevicePointer_v2",
        "cuModuleGetGlobal_v2",
    ];
    let makes = |row: &&devlib::abi::Prototype| {
        !READS.contains(&row.name) && row.args.iter().any(|arg| MADE.contains(arg))
    };
    let makers: Vec<_> = devlib_cuda::Cuda::PROTOTYPES.iter().filter(makes).collect();
    for row in &makers {
        assert!(
            row.moves_ownership,
            "{} makes a handle: were it made and then reported as failed, the caller would \
             leak it, so its row says `moves_ownership: true`",
            row.name
        );
    }
    assert_eq!(makers.len(), 22, "the rows that make a handle");
}

#[test]
fn what_undoes_a_step_cannot_be_refused() {
    fn codes<C: LibraryCall>() -> usize {
        C::CODES.len()
    }
    use devlib_cuda as cu;
    // What frees, destroys, releases, unloads or pops: a test that refused it would leak what
    // the step made. Each row says `undoes: true`, which the catalogue refuses beside a code
    // a test may ask for.
    let undo = [
        codes::<cu::cuDevicePrimaryCtxRelease_v2>(),
        codes::<cu::cuDevicePrimaryCtxReset_v2>(),
        codes::<cu::cuCtxDestroy_v2>(),
        codes::<cu::cuCtxPopCurrent_v2>(),
        codes::<cu::cuMemFree_v2>(),
        codes::<cu::cuMemFreeHost>(),
        codes::<cu::cuMemHostUnregister>(),
        codes::<cu::cuMemAddressFree>(),
        codes::<cu::cuMemRelease>(),
        codes::<cu::cuMemUnmap>(),
        codes::<cu::cuStreamDestroy_v2>(),
        codes::<cu::cuEventDestroy_v2>(),
        codes::<cu::cuModuleUnload>(),
        codes::<cu::cuLibraryUnload>(),
        codes::<cu::cuGraphExecDestroy>(),
        codes::<cu::cuGraphDestroy>(),
        codes::<cu::cuGreenCtxDestroy>(),
        codes::<cu::cuDestroyExternalMemory>(),
        codes::<cu::cuDestroyExternalSemaphore>(),
    ];
    assert_eq!(undo, [0; 19]);
    let rows = devlib_cuda::Cuda::PROTOTYPES
        .iter()
        .filter(|row| row.undoes);
    assert_eq!(rows.count(), undo.len(), "the rows that undo a step");
}

/// Every row whose import may or may not close the descriptor after a failure is one whose
/// owner hands it a placed number and settles through `devlib::handover`: `ExternalMemory`'s
/// import and `ExternalSemaphore`'s. A new `varies` row is added here with its owner's
/// handover.
#[test]
fn each_row_whose_import_varies_is_settled_through_the_handover() {
    use devlib::abi::Taken;
    let varies: Vec<_> = devlib_cuda::Cuda::PROTOTYPES
        .iter()
        .filter(|row| row.takes.is_some_and(|t| t.when == Taken::Varies))
        .map(|row| row.name)
        .collect();
    assert_eq!(
        varies,
        ["cuImportExternalMemory", "cuImportExternalSemaphore"]
    );
}
