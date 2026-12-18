//! A stream through its owner, [`Stream`], on the driver: a value queued on the stream is
//! handed to a handler on a thread of the library's, a full table hands its value back, the
//! polled shape yields the same values on the caller's thread, and a stream dropped with
//! calls queued still runs them.
//!
//! It makes a context and two streams, launches nothing on the device: a default test. Where
//! the driver or a device is absent, it says so and passes.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use devlib::LoadError;
use devlib::lease::{Concurrent, Ledger, Polled, SharedLeases, SubmitError};
use devlib::test_util::absent;
use devlib_cuda::{Stream, StreamError, abi};
use worldports_host::Host;

#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:host-calls" = devlib::Version::number(10000)))]
struct Calls {
    cuInit: _,
    cuDeviceGet: _,
    cuCtxCreate_v2: _,
    cuCtxDestroy_v2: _,
    cuStreamCreate: _,
    cuStreamDestroy_v2: _,
    cuStreamSynchronize: _,
    cuLaunchHostFunc: _,
    cuStreamAddCallback: _,
}

const OK: abi::CUresult = abi::CUresult::SUCCESS;

/// What a call lends: a quote to record, owned.
type Lent = (u32, String);

/// How many calls may be queued on a stream.
const SLOTS: usize = 8;

/// What the handler saw: how many values, their numbers added up, and the last thread.
static SEEN: AtomicU64 = AtomicU64::new(0);
static SUM: AtomicU64 = AtomicU64::new(0);
static ON: LazyLock<std::sync::Mutex<Option<ThreadId>>> = LazyLock::new(Default::default);

/// The handler: it runs on the library's thread, concurrently with the test.
fn record(lent: Lent, status: abi::CUresult) {
    assert_eq!(status, OK, "the work before the call");
    assert_eq!(lent.1, "SPX 4500 call");
    SUM.fetch_add(u64::from(lent.0), Ordering::Relaxed);
    *ON.lock().expect("unpoisoned") = Some(thread::current().id());
    SEEN.fetch_add(1, Ordering::Release);
}

fn quote(n: u32) -> Lent {
    (n, String::from("SPX 4500 call"))
}

#[test]
fn values_queued_on_a_stream_reach_the_handler_on_the_librarys_thread() {
    static TABLE: LazyLock<SharedLeases<Lent, SLOTS, abi::CUresult>> =
        LazyLock::new(SharedLeases::new);
    static YIELDED: LazyLock<SharedLeases<Lent, SLOTS, abi::CUresult>> =
        LazyLock::new(SharedLeases::new);
    static HANDLER: fn(Lent, abi::CUresult) = record;

    let w = Host;
    let gpu = match Calls::resolve(&w) {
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
    let mut context: abi::CUcontext = core::ptr::null_mut();
    // SAFETY: `context` is valid for the write; the context is destroyed once, below.
    let created = unsafe { gpu.cuCtxCreate_v2(&raw mut context, 0, device) };
    assert_eq!(created, OK);

    // The library's own shape: the handler runs on its thread.
    // SAFETY: the context made above is current on this thread until it is destroyed.
    let mut stream: Stream<Host, Lent, Concurrent<_>, SLOTS> =
        unsafe { Stream::new(&gpu, 0, &TABLE, &HANDLER) }.expect("a stream");
    // SAFETY: as above.
    let again = unsafe { Stream::new(&gpu, 0, &TABLE, &HANDLER) };
    assert!(
        matches!(again, Err(StreamError::Claimed)),
        "a table has one owner"
    );
    let (mut queued, mut full) = (0_u32, 0_u32);
    for n in 1..=200 {
        let mut lent = quote(n);
        loop {
            // The two rows in turn.
            let taken = if n % 2 == 0 {
                // SAFETY: the stream's context is current.
                unsafe { stream.host(&gpu, lent) }
            } else {
                // SAFETY: as above.
                unsafe { stream.after(&gpu, lent) }
            };
            match taken {
                Ok(()) => break,
                Err(SubmitError::Full(back)) => {
                    // Eight are queued: the value came back, and the stream is given time.
                    full += 1;
                    lent = back;
                    thread::yield_now();
                }
                Err(other) => panic!("{other:?}"),
            }
        }
        queued += 1;
    }
    // SAFETY: the stream's context is current.
    assert_eq!(unsafe { stream.synchronize(&gpu) }, OK);
    assert_eq!(SEEN.load(Ordering::Acquire), 200, "each ran once");
    assert_eq!(SUM.load(Ordering::Relaxed), 200 * 201 / 2);
    let on = ON.lock().expect("unpoisoned").expect("a handler ran");
    assert_ne!(on, thread::current().id(), "on a thread of the library's");
    let ledger = stream.ledger();
    assert_eq!((ledger.out, ledger.stray, ledger.abandoned), (0, 0, 0));
    if Ledger::COUNTED {
        assert_eq!((ledger.lent, ledger.returned), (200, 200), "{ledger:?}");
    }

    // A stream dropped with calls queued: the library runs them afterwards, and the table,
    // which lives for the process, still holds what they were lent.
    for n in 0..4 {
        // SAFETY: the stream's context is current.
        unsafe { stream.host(&gpu, quote(n)) }.expect("queued");
    }
    drop(stream);
    let until = Instant::now() + Duration::from_secs(20);
    while SEEN.load(Ordering::Acquire) < 204 {
        assert!(
            Instant::now() < until,
            "the calls of a destroyed stream ran"
        );
        thread::yield_now();
    }

    // The adapter: nothing of the test's runs on the library's thread.
    // SAFETY: the context made above is current.
    let mut stream: Stream<Host, Lent, Polled, SLOTS> =
        unsafe { Stream::polled(&gpu, 0, &YIELDED) }.expect("a stream");
    for n in 1..=3 {
        // SAFETY: the stream's context is current.
        unsafe { stream.host(&gpu, quote(n)) }.expect("queued");
    }
    // SAFETY: as above.
    unsafe { stream.after(&gpu, quote(4)) }.expect("queued");
    // SAFETY: as above.
    assert_eq!(unsafe { stream.synchronize(&gpu) }, OK);
    let mut taken = Vec::new();
    while let Some((lent, status)) = stream.next() {
        assert_eq!(status, OK);
        taken.push(lent.0);
    }
    assert_eq!(taken, [1, 2, 3, 4], "in the order the stream reached them");
    assert_eq!(SEEN.load(Ordering::Acquire), 204, "no handler ran for them");
    assert_eq!(stream.outstanding(), 0);
    drop(stream);

    // A create the library refuses leaves the table unclaimed: the next stream takes it.
    static THIRD: LazyLock<SharedLeases<Lent, SLOTS, abi::CUresult>> =
        LazyLock::new(SharedLeases::new);
    // SAFETY: the context made above is current; the flags are ones the library refuses.
    let refused = unsafe { Stream::<Host, Lent, Polled, SLOTS>::polled(&gpu, 0xdead, &THIRD) };
    assert!(
        matches!(refused, Err(StreamError::Refused { .. })),
        "{refused:?}"
    );
    // The handler's shape first, then polled: values queued before the change and after it
    // all come back from `next`, and the handler runs for none of them once it is taken away.
    // SAFETY: the context made above is current.
    let mut stream: Stream<Host, Lent, Concurrent<_>, SLOTS> =
        unsafe { Stream::new(&gpu, 0, &THIRD, &HANDLER) }.expect("the table was not claimed");
    // SAFETY: the stream's context is current.
    unsafe { stream.host(&gpu, quote(1)) }.expect("queued");
    // SAFETY: as above.
    assert_eq!(unsafe { stream.synchronize(&gpu) }, OK);
    assert_eq!(SEEN.load(Ordering::Acquire), 205, "the handler ran for it");
    let mut stream = stream.into_polled();
    for n in 2..=3 {
        // SAFETY: the stream's context is current.
        unsafe { stream.host(&gpu, quote(n)) }.expect("queued");
    }
    // SAFETY: as above.
    assert_eq!(unsafe { stream.synchronize(&gpu) }, OK);
    let turned: Vec<u32> = std::iter::from_fn(|| stream.next())
        .map(|(l, _)| l.0)
        .collect();
    assert_eq!(turned, [2, 3]);
    assert_eq!(SEEN.load(Ordering::Acquire), 205, "no handler ran for them");
    // Nothing is out, so a sweep hands nothing back.
    let mut swept = 0;
    // SAFETY: nothing is queued on the stream: it was synchronized above.
    unsafe { stream.sweep(|_| swept += 1) };
    assert_eq!((swept, stream.ledger().abandoned), (0, 0));
    drop(stream);

    // SAFETY: the context came from the call above, everything made in it is gone, and it is
    // not used again.
    assert_eq!(unsafe { gpu.always().cuCtxDestroy_v2(context) }, OK);
    eprintln!(
        "host calls: {queued} values reached the handler on a thread of the library's \
         ({full} submits found the 8 slots full and got their value back); 4 queued on a \
         stream that was then dropped ran all the same; 4 taken from the polled stream in order"
    );
}
