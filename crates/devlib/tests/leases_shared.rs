//! The shared lease table on real threads: a library that completes on a thread of its own,
//! delivered to a handler there, or queued for the consumer. Every interleaving of the same
//! moves is model-checked in `tests/loom`; this is the table as a program meets it, and it
//! runs under Miri.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, mpsc};
use std::thread;

use devlib::lease::{
    SharedDoor, SharedLeases, Status, SubmitError, arrived_concurrent, queued_concurrent,
};

/// A context on its way to the library's thread.
struct Ctx(*mut core::ffi::c_void);
// SAFETY: a context is what a library carries to its own thread.
unsafe impl Send for Ctx {}

const ROUNDS: u64 = if cfg!(miri) { 40 } else { 20_000 };

static SUM: AtomicU64 = AtomicU64::new(0);
static COUNT: AtomicU64 = AtomicU64::new(0);

fn on_done(lent: Vec<u64>, status: Status) {
    assert!(status.is_ok());
    SUM.fetch_add(lent[0], Ordering::Relaxed);
    COUNT.fetch_add(1, Ordering::Relaxed);
}

#[test]
fn a_library_thread_completes_what_the_consumer_lends() {
    static TABLE: LazyLock<SharedLeases<Vec<u64>, 4>> = LazyLock::new(SharedLeases::new);
    static HANDLER: fn(Vec<u64>, Status) = on_done;
    let mut door = SharedDoor::new(&TABLE, &HANDLER).expect("unclaimed");
    assert!(
        SharedDoor::polled(&*TABLE).is_none(),
        "a table has one owner"
    );
    let (to_library, submitted) = mpsc::channel::<Ctx>();
    let library = thread::spawn(move || {
        for ctx in submitted {
            // SAFETY: a context of the door above, made with a handler of this type.
            unsafe {
                arrived_concurrent::<fn(Vec<u64>, Status), Vec<u64>, Status, 4>(ctx.0, Status(0));
            }
        }
    });
    let mut full = 0_u64;
    for n in 1..=ROUNDS {
        let mut lent = vec![n];
        let lease = loop {
            match door.lend(lent) {
                Ok(lease) => break lease,
                Err(SubmitError::Full(back)) => {
                    full += 1;
                    lent = back;
                    thread::yield_now();
                }
                Err(other) => panic!("{other:?}"),
            }
        };
        let ctx = Ctx(door.context(&lease));
        door.settle(lease, 0).expect("taken");
        to_library.send(ctx).expect("the library runs");
    }
    drop(to_library);
    library.join().expect("joined");
    assert_eq!(COUNT.load(Ordering::Relaxed), ROUNDS);
    assert_eq!(SUM.load(Ordering::Relaxed), ROUNDS * (ROUNDS + 1) / 2);
    let ledger = door.ledger();
    assert_eq!(
        (ledger.out, ledger.stray, ledger.abandoned),
        (0, 0, 0),
        "{ledger:?}"
    );
    if devlib::lease::Ledger::COUNTED {
        assert_eq!((ledger.lent, ledger.returned), (ROUNDS, ROUNDS));
    }
    println!("shared: {ROUNDS} leases over 4 slots, {full} submits found the table full");
}

#[test]
fn the_polled_adapter_hands_completions_to_the_consumers_thread() {
    static TABLE: LazyLock<SharedLeases<Vec<u64>, 4>> = LazyLock::new(SharedLeases::new);
    let mut door = SharedDoor::polled(&*TABLE).expect("unclaimed");
    let (to_library, submitted) = mpsc::channel::<(Ctx, i32)>();
    let library = thread::spawn(move || {
        for (ctx, status) in submitted {
            // SAFETY: a context of the door above.
            unsafe { queued_concurrent::<Vec<u64>, Status, 4>(ctx.0, Status(status)) };
        }
    });
    let (mut sum, mut taken, mut sent) = (0_u64, 0_u64, 0_u64);
    while taken < ROUNDS {
        if sent < ROUNDS {
            match door.lend(vec![sent + 1]) {
                Ok(lease) => {
                    let ctx = Ctx(door.context(&lease));
                    door.settle(lease, 0).expect("taken");
                    sent += 1;
                    let status = i32::try_from(sent % 7).expect("small");
                    to_library.send((ctx, status)).expect("the library runs");
                }
                Err(SubmitError::Full(_)) => {}
                Err(other) => panic!("{other:?}"),
            }
        }
        while let Some((lent, status)) = door.next() {
            assert_eq!(
                u64::from(status.0.unsigned_abs()),
                lent[0] % 7,
                "a value and its own status"
            );
            sum += lent[0];
            taken += 1;
        }
        thread::yield_now();
    }
    drop(to_library);
    library.join().expect("joined");
    assert_eq!(sum, ROUNDS * (ROUNDS + 1) / 2);
    assert_eq!(door.outstanding(), 0);
    assert!(door.next().is_none());
}

#[test]
fn a_refused_submit_hands_the_value_back() {
    static TABLE: LazyLock<SharedLeases<String, 2>> = LazyLock::new(SharedLeases::new);
    let mut door = SharedDoor::polled(&*TABLE).expect("unclaimed");
    let lease = door.lend("kept".to_owned()).expect("a slot");
    match door.settle(lease, -12) {
        Err(SubmitError::Refused { code: -12, lent }) => assert_eq!(lent, "kept"),
        other => panic!("{other:?}"),
    }
    assert_eq!(door.outstanding(), 0);
    assert!(door.lend("a".to_owned()).is_ok() && door.lend("b".to_owned()).is_ok());
    assert!(matches!(
        door.lend("c".to_owned()),
        Err(SubmitError::Full(_))
    ));
}

/// A lease the library will never end is taken back by a sweep, and its slot is lent again.
#[test]
fn a_sweep_takes_back_the_leases_the_library_dropped() {
    static TABLE: LazyLock<SharedLeases<Vec<u64>, 2>> = LazyLock::new(SharedLeases::new);
    let mut door = SharedDoor::polled(&*TABLE).expect("unclaimed");
    let first = door.lend(vec![1]).expect("room");
    let stale = door.context(&first);
    door.settle(first, 0).expect("taken");
    let second = door.lend(vec![2]).expect("room");
    door.settle(second, 0).expect("taken");
    assert!(matches!(door.lend(vec![3]), Err(SubmitError::Full(_))));
    let mut back = Vec::new();
    // SAFETY: no library exists here: nothing ends the two leases.
    unsafe { door.sweep(|lent| back.push(lent[0])) };
    back.sort_unstable();
    assert_eq!(back, [1, 2]);
    let ledger = door.ledger();
    assert_eq!(ledger.out, 0);
    if devlib::lease::Ledger::COUNTED {
        assert_eq!(ledger.abandoned, 2, "{ledger:?}");
    }
    // The slots are free again; a context of a swept lease that arrives now is stray.
    // SAFETY: a context of this door.
    unsafe { queued_concurrent::<Vec<u64>, Status, 2>(stale, Status(0)) };
    assert!(door.next().is_none());
    let again = door.lend(vec![4]).expect("the swept slots are lent again");
    door.settle(again, 0).expect("taken");
    // SAFETY: as above.
    unsafe { door.sweep(drop) };
}

/// A door whose handler is taken away: a lease that was out ends in the queue, not in the
/// handler it was lent under.
#[test]
fn a_lease_out_when_the_handler_stops_comes_back_from_next() {
    static RAN: AtomicU64 = AtomicU64::new(0);
    fn count(_: Vec<u64>, _: Status) {
        RAN.fetch_add(1, Ordering::Relaxed);
    }
    static TABLE: LazyLock<SharedLeases<Vec<u64>, 2>> = LazyLock::new(SharedLeases::new);
    static HANDLER: fn(Vec<u64>, Status) = count;
    let mut door = SharedDoor::new(&TABLE, &HANDLER).expect("unclaimed");
    let lease = door.lend(vec![7]).expect("room");
    let ctx = Ctx(door.context(&lease));
    door.settle(lease, 0).expect("taken");
    door.stop_handler();
    thread::spawn(move || {
        let ctx = ctx;
        // SAFETY: a context of the door above, made with a handler of this type.
        unsafe {
            arrived_concurrent::<fn(Vec<u64>, Status), Vec<u64>, Status, 2>(ctx.0, Status(3));
        }
    })
    .join()
    .expect("joined");
    assert_eq!(RAN.load(Ordering::Relaxed), 0, "no handler ran");
    let (lent, status) = door.next().expect("queued for the consumer");
    assert_eq!((lent, status.0), (vec![7], 3));
}
