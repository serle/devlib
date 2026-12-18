//! An event and the stream's completion word on the real device: a stream held by a wait on a
//! word of mapped host memory, released when the host writes it; the completion word written
//! after it and seen by the host; the event recorded behind both, complete only then; and the
//! event's count of its context. Where the library or a device is absent, the test says so and
//! passes.

use core::ffi::c_void;
use core::sync::atomic::{AtomicU64, Ordering};
use core::{hint, ptr};
use std::thread;
use std::time::{Duration, Instant};

use devlib::LoadError;
use devlib::test_util::{Seen, Watch, absent};
use devlib_cuda::{Context, Event, NotEnded, abi, wait_word, write_word};
use worldports::World;
use worldports_host::observed;

/// The entries the test calls.
#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:mem-ops" = devlib::Version::number(11070)))]
struct Events {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceGetUuid_v2: _,
    cuDeviceGetAttribute: _,
    cuDevicePrimaryCtxRetain: _,
    cuDevicePrimaryCtxRelease_v2: _,
    cuCtxPushCurrent_v2: _,
    cuCtxPopCurrent_v2: _,
    cuMemHostAlloc: _,
    cuMemFreeHost: _,
    cuMemHostGetDevicePointer_v2: _,
    cuStreamCreate: _,
    cuStreamDestroy_v2: _,
    cuStreamSynchronize: _,
    cuStreamWriteValue64_v2: _,
    cuStreamWaitValue64_v2: _,
    cuEventCreate: _,
    cuEventRecord: _,
    cuEventQuery: _,
    cuEventSynchronize: _,
    cuEventDestroy_v2: _,
}

const OK: abi::CUresult = abi::CUresult::SUCCESS;

fn resolve<W: World>(w: &W) -> Option<devlib_cuda::Bound<W, &'static Events>> {
    match Events::resolve(w) {
        Ok(gpu) => Some(gpu),
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            absent("libcuda.so.1 is not installed");
            None
        }
        Err(other) => panic!("libcuda is installed and did not resolve: {other}"),
    }
}

#[test]
fn a_held_stream_writes_its_completion_word_and_completes_its_event_once_released() {
    let watch = Watch::family("cuda");
    let w = observed! { observer: watch.clone() };
    let Some(gpu) = resolve(&w) else { return };
    let context = match Context::primary(&gpu, 0) {
        Ok(context) => context,
        Err(e) if e.code() == abi::CUresult::NO_DEVICE => {
            return absent("the driver lists no device");
        }
        Err(e) => panic!("{e}"),
    };
    let current = context.current().expect("current");
    let mut ops = 0;
    // SAFETY: `ops` is valid for the write; the device is the context's.
    let asked = unsafe {
        gpu.cuDeviceGetAttribute(
            &raw mut ops,
            abi::CUdevice_attribute::CAN_USE_64_BIT_STREAM_MEM_OPS,
            context.device(),
        )
    };
    assert_eq!(asked, OK);
    if ops == 0 {
        return absent("the device has no 64-bit stream memory operations");
    }

    // Two words of host memory, mapped for the device: the gate the stream waits on, and the
    // completion word it writes.
    let mut host: *mut c_void = ptr::null_mut();
    let flags = abi::MemHostAllocFlags::DEVICEMAP;
    // SAFETY: the context is current and `host` is valid for the write.
    let allocated = unsafe { gpu.cuMemHostAlloc(&raw mut host, 16, flags.0) };
    assert_eq!(allocated, OK);
    let words = host.cast::<AtomicU64>();
    // SAFETY: the allocation holds two aligned `u64`s; nothing else reaches them yet.
    unsafe { words.write(AtomicU64::new(0)) };
    let second = words.wrapping_add(1);
    // SAFETY: as above, the second word.
    unsafe { second.write(AtomicU64::new(0)) };
    // SAFETY: both words are initialised and live until the free at the end, after the last
    // use of either reference; the device writes them only through atomics' memory.
    let gate = unsafe { &*words };
    // SAFETY: as above.
    let done = unsafe { &*second };
    let mut device = 0;
    // SAFETY: `host` is mapped memory of `cuMemHostAlloc`, and `device` valid for the write.
    let mapped = unsafe { gpu.cuMemHostGetDevicePointer_v2(&raw mut device, host, 0) };
    assert_eq!(mapped, OK);

    let mut stream = ptr::null_mut();
    // SAFETY: the context is current; `stream` is valid for the write.
    assert_eq!(unsafe { gpu.cuStreamCreate(&raw mut stream, 1) }, OK);
    let event = Event::new(&gpu, &context, abi::CUevent_flags::DISABLE_TIMING).expect("an event");
    assert_eq!(
        context.counts(),
        2,
        "the event holds a count of its context"
    );
    assert!(
        event.is_complete(&gpu).expect("query"),
        "an event never recorded is complete"
    );

    // SAFETY: the stream is live and current; the gate is mapped, aligned and outlives the
    // stream's work (it is synchronized before the free); the host writes it below.
    unsafe { wait_word(&gpu, stream, device, 7, abi::CUstreamWaitValue_flags::GEQ) }.expect("wait");
    // SAFETY: as above, the completion word.
    unsafe { write_word(&gpu, stream, device + 8, 42) }.expect("write");
    // SAFETY: the stream is live and of the event's context.
    unsafe { event.record(&gpu, stream) }.expect("record");
    thread::sleep(Duration::from_millis(50));
    assert!(
        !event.is_complete(&gpu).expect("query"),
        "the stream is held at the gate"
    );
    assert_eq!(done.load(Ordering::Acquire), 0);

    let opened = Instant::now();
    gate.store(7, Ordering::Release);
    while !event.is_complete(&gpu).expect("query") {
        assert!(opened.elapsed() < Duration::from_secs(5), "the gate opened");
        hint::spin_loop();
    }
    let latency = opened.elapsed();
    assert_eq!(
        done.load(Ordering::Acquire),
        42,
        "the completion word is written"
    );
    event.synchronize(&gpu).expect("synchronize");

    // SAFETY: the stream is live and current.
    assert_eq!(unsafe { gpu.cuStreamSynchronize(stream) }, OK);
    // SAFETY: the stream's work is over and it is not used again.
    assert_eq!(unsafe { gpu.cuStreamDestroy_v2(stream) }, OK);
    // SAFETY: nothing reads the words after this (`gate` and `done` are not used again), and
    // no work of the device's is left to write them.
    assert_eq!(unsafe { gpu.cuMemFreeHost(host) }, OK);
    drop(current);

    // The context is held by the event: its release is refused, then the event's destroy gives
    // the last count back.
    let context = match context.release() {
        Err(e) if matches!(e.error(), NotEnded::Shared) => e.into_owner(),
        other => panic!("{other:?}"),
    };
    drop(context);
    assert_eq!(watch.of("cuda.cuDevicePrimaryCtxRelease_v2").entered, 0);
    event.destroy().expect("the event is destroyed");
    assert_eq!(watch.of("cuda.cuEventDestroy_v2"), Seen::ONCE);
    assert_eq!(watch.of("cuda.cuDevicePrimaryCtxRelease_v2"), Seen::ONCE);
    println!("events: gate opened to event complete in {latency:?}");
}
