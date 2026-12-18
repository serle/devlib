//! What a stream carries with no kernel, on the real device: fills and copies, events around
//! them, words written and waited for, host functions, and a fill captured into a graph and
//! launched. Each result is read back from the device, and every failure the driver answers
//! is told to the observer as a failure.
//!
//! No module is loaded and no kernel is launched. Where the library or a device is absent,
//! the test says so and passes.

use core::ffi::{c_uint, c_void};
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use devlib::LoadError;
use devlib::test_util::{Watch, absent};
use devlib_cuda::{abi, cuCtxSynchronize};
use worldports::{Call, World};
use worldports_host::observed;

/// The entries the test calls. The floor is the newest of them: a graph made ready with
/// parameters.
#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:streams" = devlib::Version::number(12000)))]
struct Streams {
    cuInit: _,
    cuDeviceGet: _,
    cuCtxCreate_v2: _,
    cuCtxDestroy_v2: _,
    cuCtxSetCurrent: _,
    cuCtxSynchronize: _,
    cuMemAlloc_v2: _,
    cuMemFree_v2: _,
    cuMemHostAlloc: _,
    cuMemHostGetDevicePointer_v2: _,
    cuMemFreeHost: _,
    cuMemsetD8Async: _,
    cuMemcpyAsync: _,
    cuMemcpyHtoDAsync_v2: _,
    cuMemcpyDtoHAsync_v2: _,
    cuMemcpyDtoH_v2: _,
    cuStreamCreate: _,
    cuStreamSynchronize: _,
    cuStreamWaitEvent: _,
    cuStreamDestroy_v2: _,
    cuStreamWriteValue32_v2: _,
    cuStreamWaitValue32_v2: _,
    cuStreamWriteValue64_v2: _,
    cuStreamWaitValue64_v2: _,
    cuStreamBatchMemOp_v2: _,
    cuLaunchHostFunc: _,
    cuStreamAddCallback: _,
    cuEventCreate: _,
    cuEventRecord: _,
    cuEventQuery: _,
    cuEventSynchronize: _,
    cuEventElapsedTime: _,
    cuEventDestroy_v2: _,
    cuStreamBeginCapture_v2: _,
    cuStreamEndCapture: _,
    cuGraphInstantiateWithParams: _,
    cuGraphLaunch: _,
    cuGraphExecUpdate_v2: _,
    cuGraphExecDestroy: _,
    cuGraphDestroy: _,
}

type Bound<W> = devlib_cuda::Bound<W, &'static Streams>;

const OK: abi::CUresult = abi::CUresult::SUCCESS;
const BYTES: usize = 4096;

/// What the test makes in its context.
struct Made {
    /// Pinned host memory the device addresses too, at `mapped_at`.
    page: *mut c_void,
    mapped_at: abi::CUdeviceptr,
    /// Two pieces of device memory.
    first: abi::CUdeviceptr,
    second: abi::CUdeviceptr,
    stream: abi::CUstream,
}

/// How often the two host functions ran, and what they were handed.
static RAN: AtomicU32 = AtomicU32::new(0);

/// The host function: adds the number it is handed.
unsafe extern "C" fn host_function(state: *mut c_void) {
    // SAFETY: `state` is the test's `AtomicU32`, which outlives the stream.
    let add = unsafe { &*state.cast::<AtomicU32>() };
    RAN.fetch_add(add.load(Ordering::Acquire), Ordering::Release);
}

/// The callback: as the host function, and told how the work before it ended.
unsafe extern "C" fn callback(_: abi::CUstream, status: abi::CUresult, state: *mut c_void) {
    assert_eq!(status, OK, "the work before the callback");
    // SAFETY: as `host_function`.
    unsafe { host_function(state) };
}

/// The device memory at `from`, copied out with the call that waits.
fn read<W: World>(gpu: &Bound<W>, from: abi::CUdeviceptr) -> Vec<u8> {
    let mut bytes = vec![0x77_u8; BYTES];
    // SAFETY: `bytes` is valid for the write of its length, and `from` is that much device
    // memory.
    let copied = unsafe { gpu.cuMemcpyDtoH_v2(bytes.as_mut_ptr().cast(), from, BYTES) };
    assert_eq!(copied, OK);
    bytes
}

/// The pinned page, as bytes.
///
/// # Safety
///
/// `page` is `BYTES` of live host memory, and the stream that writes it is empty.
unsafe fn page<'a>(page: *mut c_void) -> &'a mut [u8] {
    // SAFETY: the caller's contract.
    unsafe { core::slice::from_raw_parts_mut(page.cast::<u8>(), BYTES) }
}

/// A fill, a copy on the device and a copy out, between two events; then a copy in.
fn fills_and_copies<W: World>(gpu: &Bound<W>, made: &Made) {
    let mut events: [abi::CUevent; 2] = [core::ptr::null_mut(); 2];
    for event in &mut events {
        // SAFETY: `event` is valid for the write; the event is destroyed once, below.
        let created = unsafe { gpu.cuEventCreate(&raw mut *event, 0) };
        assert_eq!(created, OK);
    }
    let [before, after] = events;
    let stream = made.stream;
    // SAFETY: the events and the stream are live; the memory named is the test's own, of
    // `BYTES` each, and the page is pinned, so the copy out may be queued.
    let answered = unsafe { gpu.cuEventRecord(before, stream) };
    assert_eq!(answered, OK, "cuEventRecord");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuMemsetD8Async(made.first, 0xab, BYTES, stream) };
    assert_eq!(answered, OK, "cuMemsetD8Async");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuMemcpyAsync(made.second, made.first, BYTES, stream) };
    assert_eq!(answered, OK, "cuMemcpyAsync");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuMemcpyDtoHAsync_v2(made.page, made.second, BYTES, stream) };
    assert_eq!(answered, OK, "cuMemcpyDtoHAsync_v2");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuEventRecord(after, stream) };
    assert_eq!(answered, OK, "cuEventRecord");
    // SAFETY: the event is live and recorded.
    let reached = unsafe { gpu.cuEventSynchronize(after) };
    assert_eq!(reached, OK);
    // SAFETY: the page is live, and the stream has passed the event recorded after the copy.
    assert!(unsafe { page(made.page) }.iter().all(|&b| b == 0xab));
    // SAFETY: the event is live.
    let complete = unsafe { gpu.cuEventQuery(after) };
    assert_eq!(complete, OK);
    let mut milliseconds: f32 = -1.0;
    // SAFETY: `milliseconds` is valid for the write, and both events are live and recorded.
    let timed = unsafe { gpu.cuEventElapsedTime(&raw mut milliseconds, before, after) };
    assert_eq!(timed, OK);
    assert!(milliseconds >= 0.0, "{milliseconds} ms between the events");

    // SAFETY: the page is live and the stream is empty.
    unsafe { page(made.page) }.fill(0x11);
    // SAFETY: the stream and the event are live, and the memory is as above.
    let answered = unsafe { gpu.cuStreamWaitEvent(stream, after, 0) };
    assert_eq!(answered, OK, "cuStreamWaitEvent");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuMemcpyHtoDAsync_v2(made.first, made.page, BYTES, stream) };
    assert_eq!(answered, OK, "cuMemcpyHtoDAsync_v2");
    // SAFETY: a context is current.
    let emptied = unsafe { gpu.cuCtxSynchronize() };
    assert_eq!(emptied, OK);
    assert!(read(gpu, made.first).iter().all(|&b| b == 0x11));
    assert!(read(gpu, made.second).iter().all(|&b| b == 0xab));
    for event in events {
        // SAFETY: the event is live, no stream waits on it, and it is not used again.
        let destroyed = unsafe { gpu.always().cuEventDestroy_v2(event) };
        assert_eq!(destroyed, OK);
    }
}

/// Words of the mapped page written by the stream, and waited for by it: singly, and as a
/// batch.
fn words_written_and_waited_for<W: World>(gpu: &Bound<W>, made: &Made) {
    // SAFETY: the page is live and the stream is empty.
    unsafe { page(made.page) }.fill(0);
    let (stream, at) = (made.stream, made.mapped_at);
    let equal = abi::CUstreamWaitValue_flags::EQ.bits();
    let at_least = abi::CUstreamWaitValue_flags::GEQ.bits();
    // SAFETY: the stream is live, and each word is in the mapped page. Each wait is for a
    // value the stream has written before it, so none holds the stream.
    let answered = unsafe { gpu.cuStreamWriteValue32_v2(stream, at, 9, 0) };
    assert_eq!(answered, OK, "cuStreamWriteValue32_v2");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuStreamWaitValue32_v2(stream, at, 9, equal) };
    assert_eq!(answered, OK, "cuStreamWaitValue32_v2");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuStreamWriteValue64_v2(stream, at + 8, 1 << 40, 0) };
    assert_eq!(answered, OK, "cuStreamWriteValue64_v2");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuStreamWaitValue64_v2(stream, at + 8, 1 << 40, at_least) };
    assert_eq!(answered, OK, "cuStreamWaitValue64_v2");
    let mut batch = [abi::CUstreamBatchMemOpParams { pad: [0; 6] }; 2];
    batch[0].writeValue = abi::CUstreamMemOpWriteValueParams {
        operation: abi::CUstreamBatchMemOpType::WRITE_VALUE_64,
        address: at + 16,
        value: abi::CUstreamMemOpValue { value64: 5 },
        flags: 0,
        alias: 0,
    };
    batch[1].waitValue = abi::CUstreamMemOpWaitValueParams {
        operation: abi::CUstreamBatchMemOpType::WAIT_VALUE_64,
        address: at + 16,
        value: abi::CUstreamMemOpValue { value64: 5 },
        flags: equal,
        alias: 0,
    };
    // SAFETY: the stream is live, `batch` is two operations valid for the read, and each word
    // is in the mapped page.
    let batched = unsafe { gpu.cuStreamBatchMemOp_v2(stream, 2, batch.as_mut_ptr(), 0) };
    assert_eq!(batched, OK);
    // SAFETY: the stream is live.
    let emptied = unsafe { gpu.cuStreamSynchronize(stream) };
    assert_eq!(emptied, OK);
    let first = made.page.cast::<u64>();
    let words = [0, 1, 2].map(|i| {
        // SAFETY: the first three words are in the page.
        let word = unsafe { first.add(i) };
        // SAFETY: the page is live and aligned, and the device writes the word, so it is read
        // as an atomic.
        unsafe { AtomicU64::from_ptr(word) }.load(Ordering::Acquire)
    });
    assert_eq!(
        words,
        [9, 1 << 40, 5],
        "the stream wrote the three words, and passed the three waits for them"
    );
}

/// A host function and a callback, each run once by the stream.
fn host_functions<W: World>(gpu: &Bound<W>, made: &Made) {
    static THREE: AtomicU32 = AtomicU32::new(3);
    static FORTY: AtomicU32 = AtomicU32::new(40);
    let three = (&raw const THREE).cast_mut().cast::<c_void>();
    let forty = (&raw const FORTY).cast_mut().cast::<c_void>();
    // SAFETY: the stream is live, and what each function is handed is a static it only reads.
    let answered = unsafe { gpu.cuLaunchHostFunc(made.stream, Some(host_function), three) };
    assert_eq!(answered, OK, "cuLaunchHostFunc");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuStreamAddCallback(made.stream, Some(callback), forty, 0) };
    assert_eq!(answered, OK, "cuStreamAddCallback");
    // SAFETY: the stream is live.
    let emptied = unsafe { gpu.cuStreamSynchronize(made.stream) };
    assert_eq!(emptied, OK);
    assert_eq!(RAN.load(Ordering::Acquire), 43, "each ran once");
}

/// A fill captured into a graph: nothing is filled until the graph is launched.
fn a_captured_fill<W: World>(gpu: &Bound<W>, made: &Made) {
    let stream = made.stream;
    let mut graph: abi::CUgraph = core::ptr::null_mut();
    // SAFETY: the stream is live and empty; the capture is ended below, into `graph`, which is
    // valid for the write and destroyed once.
    let answered = unsafe { gpu.cuStreamBeginCapture_v2(stream, abi::CUstreamCaptureMode::GLOBAL) };
    assert_eq!(answered, OK, "cuStreamBeginCapture_v2");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuMemsetD8Async(made.first, 0x33, BYTES, stream) };
    assert_eq!(answered, OK, "cuMemsetD8Async");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuStreamEndCapture(stream, &raw mut graph) };
    assert_eq!(answered, OK, "cuStreamEndCapture");
    assert!(!graph.is_null());
    assert!(
        read(gpu, made.first).iter().all(|&b| b == 0x11),
        "a captured fill fills nothing"
    );
    let mut exec: abi::CUgraphExec = core::ptr::null_mut();
    let mut params = abi::CUDA_GRAPH_INSTANTIATE_PARAMS {
        result_out: abi::CUgraphInstantiateResult::ERROR,
        ..Default::default()
    };
    // SAFETY: `exec` and `params` are valid for their writes, and the graph is live; the
    // executable graph is destroyed once, below.
    let made_ready =
        unsafe { gpu.cuGraphInstantiateWithParams(&raw mut exec, graph, &raw mut params) };
    assert_eq!(made_ready, OK);
    assert_eq!(params.result_out, abi::CUgraphInstantiateResult::SUCCESS);
    let mut info = abi::CUgraphExecUpdateResultInfo {
        result: abi::CUgraphExecUpdateResult::ERROR,
        ..Default::default()
    };
    // SAFETY: both graphs are live, and `info` is valid for the write.
    let updated = unsafe { gpu.cuGraphExecUpdate_v2(exec, graph, &raw mut info) };
    assert_eq!(updated, OK);
    assert_eq!(info.result, abi::CUgraphExecUpdateResult::SUCCESS);
    // SAFETY: the executable graph and the stream are live, and the memory the fill names is.
    let launched = unsafe { gpu.cuGraphLaunch(exec, stream) };
    assert_eq!(launched, OK);
    // SAFETY: the stream is live.
    let emptied = unsafe { gpu.cuStreamSynchronize(stream) };
    assert_eq!(emptied, OK);
    assert!(read(gpu, made.first).iter().all(|&b| b == 0x33));
    // SAFETY: the stream is empty, so no launch of the executable graph runs, and neither
    // graph is used again.
    let answered = unsafe { gpu.always().cuGraphExecDestroy(exec) };
    assert_eq!(answered, OK, "cuGraphExecDestroy");
    // SAFETY: as above.
    let answered = unsafe { gpu.always().cuGraphDestroy(graph) };
    assert_eq!(answered, OK, "cuGraphDestroy");
}

/// Makes the memory and the stream, runs each part, and unmakes them.
fn everything_in_a_context<W: World>(gpu: &Bound<W>, context: abi::CUcontext) {
    let mut made = Made {
        page: core::ptr::null_mut(),
        mapped_at: 0,
        first: 0,
        second: 0,
        stream: core::ptr::null_mut(),
    };
    let devicemap = abi::MemHostAllocFlags::DEVICEMAP.bits();
    let non_blocking: c_uint = abi::CUstream_flags::NON_BLOCKING.bits();
    // SAFETY: each out argument is valid for its write; what is made is unmade once, below.
    let answered = unsafe { gpu.cuMemHostAlloc(&raw mut made.page, BYTES, devicemap) };
    assert_eq!(answered, OK, "cuMemHostAlloc");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuMemAlloc_v2(&raw mut made.first, BYTES) };
    assert_eq!(answered, OK, "cuMemAlloc_v2");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuMemAlloc_v2(&raw mut made.second, BYTES) };
    assert_eq!(answered, OK, "cuMemAlloc_v2");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuStreamCreate(&raw mut made.stream, non_blocking) };
    assert_eq!(answered, OK, "cuStreamCreate");
    // SAFETY: `mapped_at` is valid for the write, and the page was allocated with `DEVICEMAP`.
    let mapped = unsafe { gpu.cuMemHostGetDevicePointer_v2(&raw mut made.mapped_at, made.page, 0) };
    assert_eq!(mapped, OK);

    fills_and_copies(gpu, &made);
    words_written_and_waited_for(gpu, &made);
    host_functions(gpu, &made);
    a_captured_fill(gpu, &made);

    // With no context current the driver refuses to wait for one; the context is then made
    // current again, as it was.
    // SAFETY: null leaves the thread with no current context.
    let cleared = unsafe { gpu.cuCtxSetCurrent(core::ptr::null_mut()) };
    // SAFETY: the call takes nothing.
    let no_context = unsafe { gpu.cuCtxSynchronize() };
    // SAFETY: the context is live.
    let restored = unsafe { gpu.cuCtxSetCurrent(context) };
    assert_eq!(
        [cleared, no_context, restored],
        [OK, abi::CUresult::INVALID_CONTEXT, OK]
    );

    // SAFETY: the stream is live and empty, the memory came from the calls above and no work
    // names it, and none of it is used again.
    let answered = unsafe { gpu.always().cuStreamDestroy_v2(made.stream) };
    assert_eq!(answered, OK, "cuStreamDestroy_v2");
    // SAFETY: as above.
    let answered = unsafe { gpu.always().cuMemFree_v2(made.second) };
    assert_eq!(answered, OK, "cuMemFree_v2");
    // SAFETY: as above.
    let answered = unsafe { gpu.always().cuMemFree_v2(made.first) };
    assert_eq!(answered, OK, "cuMemFree_v2");
    // SAFETY: as above.
    let answered = unsafe { gpu.always().cuMemFreeHost(made.page) };
    assert_eq!(answered, OK, "cuMemFreeHost");
}

#[test]
fn a_stream_fills_copies_writes_words_runs_host_functions_and_launches_a_captured_graph() {
    let watch = Watch::family("cuda");
    let w = observed! { observer: watch.clone() };
    let gpu = match Streams::resolve(&w) {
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
    everything_in_a_context(&gpu, context);
    // SAFETY: the context came from the call above, everything made in it is gone, and it is
    // not used again.
    let destroyed = unsafe { gpu.always().cuCtxDestroy_v2(context) };
    assert_eq!(destroyed, OK);

    // Every entry of the table was called on the driver, and one call failed: the wait with
    // no context.
    assert_eq!(
        watch.all().len(),
        40 + 2,
        "every entry of the table, and the two calls of binding: {:?}",
        watch.all()
    );
    assert!(watch.all().values().all(|seen| seen.refused == 0));
    let failures: u32 = watch.all().values().map(|seen| seen.failed).sum();
    assert_eq!(failures, 1, "{:?}", watch.all());
    assert_eq!(watch.of(cuCtxSynchronize::ENTRY).failed, 1);
}
