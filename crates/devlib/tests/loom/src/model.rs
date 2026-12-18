//! Every interleaving of the consumer's thread with one or two threads of the library's, over
//! a table of two or three slots.
//!
//! What must hold in each: a value lent is handed to exactly one party exactly once (the
//! handler, a polled consumer, or the refused submit); no slot is handed out while a thread
//! still uses it (loom's cells fail a concurrent access); nothing is lost on either stack.

use core::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};

use loom::thread;

use crate::lease::{
    SharedDoor, SharedLeases, Status, SubmitError, arrived_concurrent, queued_concurrent,
};

/// A raw context, to hand to a model thread.
#[derive(Clone, Copy)]
struct Ctx(*mut c_void);
// SAFETY: a context is what a library carries to its own thread.
unsafe impl Send for Ctx {}

fn table<const N: usize>() -> &'static SharedLeases<u32, N> {
    Box::leak(Box::new(SharedLeases::new()))
}

/// The handler's sum of what it was given, per model run.
struct Sum(AtomicU32, AtomicU32);

fn handler(sum: &'static Sum) -> &'static (impl Fn(u32, Status) + Sync) {
    Box::leak(Box::new(move |lent: u32, _: Status| {
        sum.0.fetch_add(lent, SeqCst);
        sum.1.fetch_add(1, SeqCst);
    }))
}

fn fire<H: Fn(u32, Status) + Sync, const N: usize>(_: &H, ctx: Ctx) {
    let ctx = ctx;
    // SAFETY: a context of a door of these types, made with a handler of type `H`.
    unsafe { arrived_concurrent::<H, u32, Status, N>(ctx.0, Status(0)) };
}

/// Two leases ended by two threads of the library's while the consumer starts a third: each
/// handler runs once, and the third lease finds a slot only once one is free.
#[test]
fn two_library_threads_complete_while_the_consumer_lends() {
    loom::model(|| {
        let sum: &'static Sum = Box::leak(Box::new(Sum(AtomicU32::new(0), AtomicU32::new(0))));
        let h = handler(sum);
        let mut door = SharedDoor::new(table::<2>(), h).expect("unclaimed");
        let a = door.lend(1).expect("a slot");
        let b = door.lend(2).expect("a slot");
        let (ca, cb) = (Ctx(door.context(&a)), Ctx(door.context(&b)));
        assert!(door.settle(a, 0).is_ok() && door.settle(b, 0).is_ok());
        let t1 = thread::spawn(move || fire::<_, 2>(h, ca));
        let t2 = thread::spawn(move || fire::<_, 2>(h, cb));
        // The table is full until a library thread frees a slot.
        let third = match door.lend(4) {
            Ok(lease) => Some(Ctx(door.context(&lease))),
            Err(SubmitError::Full(4)) => None,
            Err(other) => panic!("{other:?}"),
        };
        t1.join().expect("joined");
        t2.join().expect("joined");
        let third = third.unwrap_or_else(|| {
            let lease = door.lend(4).expect("both slots are free now");
            Ctx(door.context(&lease))
        });
        fire::<_, 2>(h, third);
        assert_eq!((sum.0.load(SeqCst), sum.1.load(SeqCst)), (7, 3));
        assert_eq!(door.outstanding(), 0);
        // Both slots are free again, and no more.
        assert!(door.lend(8).is_ok() && door.lend(16).is_ok());
        assert!(matches!(door.lend(32), Err(SubmitError::Full(32))));
    });
}

/// A submit the library refuses while a thread of its own ends the same lease: exactly one of
/// the two gets the value.
#[test]
fn a_refused_submit_races_its_own_completion() {
    loom::model(|| {
        let sum: &'static Sum = Box::leak(Box::new(Sum(AtomicU32::new(0), AtomicU32::new(0))));
        let h = handler(sum);
        let mut door = SharedDoor::new(table::<2>(), h).expect("unclaimed");
        let lease = door.lend(5).expect("a slot");
        let ctx = Ctx(door.context(&lease));
        let t = thread::spawn(move || fire::<_, 2>(h, ctx));
        let back = match door.settle(lease, -5) {
            Err(SubmitError::Refused { code: -5, lent }) => lent,
            Err(SubmitError::Spent { code: -5 }) => 0,
            other => panic!("{other:?}"),
        };
        t.join().expect("joined");
        assert_eq!(
            back + sum.0.load(SeqCst),
            5,
            "handed back, or handled: never both"
        );
        assert_eq!(sum.1.load(SeqCst), u32::from(back == 0));
        assert_eq!(door.outstanding(), 0);
        assert!(door.lend(1).is_ok() && door.lend(2).is_ok());
    });
}

/// One command answered twice, by two threads: one handler runs.
#[test]
fn a_second_completion_of_one_lease_is_stray() {
    loom::model(|| {
        let sum: &'static Sum = Box::leak(Box::new(Sum(AtomicU32::new(0), AtomicU32::new(0))));
        let h = handler(sum);
        let mut door = SharedDoor::new(table::<2>(), h).expect("unclaimed");
        let lease = door.lend(9).expect("a slot");
        let ctx = Ctx(door.context(&lease));
        assert!(door.settle(lease, 0).is_ok());
        let t1 = thread::spawn(move || fire::<_, 2>(h, ctx));
        let t2 = thread::spawn(move || fire::<_, 2>(h, ctx));
        t1.join().expect("joined");
        t2.join().expect("joined");
        assert_eq!((sum.0.load(SeqCst), sum.1.load(SeqCst)), (9, 1));
    });
}

/// The polled adapter: two threads of the library's queue completions while the consumer
/// takes them and lends again. Nothing is lost, nothing comes twice, and a slot is reused
/// only after its completion was taken.
#[test]
fn the_polled_hand_off_loses_and_repeats_nothing() {
    loom::model(|| {
        let mut door = SharedDoor::polled(table::<3>()).expect("unclaimed");
        let a = door.lend(1).expect("a slot");
        let b = door.lend(2).expect("a slot");
        let (ca, cb) = (Ctx(door.context(&a)), Ctx(door.context(&b)));
        assert!(door.settle(a, 0).is_ok() && door.settle(b, 0).is_ok());
        let queue = |ctx: Ctx, status: i32| {
            let ctx = ctx;
            // SAFETY: a context of a door of these types.
            unsafe { queued_concurrent::<u32, Status, 3>(ctx.0, Status(status)) };
        };
        let t1 = thread::spawn(move || queue(ca, 10));
        let t2 = thread::spawn(move || queue(cb, 20));
        let mut seen = Vec::new();
        // Taken while the library's threads run: whatever has landed.
        while let Some((lent, status)) = door.next() {
            seen.push((lent, status.0));
        }
        // A third lease while they run: the third slot, or one whose completion was taken.
        let c = door.lend(4).expect("one of three slots is free");
        let cc = Ctx(door.context(&c));
        assert!(door.settle(c, 0).is_ok());
        t1.join().expect("joined");
        t2.join().expect("joined");
        queue(cc, 40);
        while let Some((lent, status)) = door.next() {
            seen.push((lent, status.0));
        }
        seen.sort_unstable();
        assert_eq!(seen, [(1, 10), (2, 20), (4, 40)]);
        assert_eq!(door.outstanding(), 0);
        assert!(door.lend(1).is_ok() && door.lend(2).is_ok() && door.lend(3).is_ok());
        assert!(matches!(door.lend(4), Err(SubmitError::Full(4))));
    });
}

/// A handler's panic on the library's thread is kept, and resumed on the consumer's.
#[test]
fn a_handlers_panic_crosses_to_the_consumers_thread() {
    loom::model(|| {
        let h: &'static _ = Box::leak(Box::new(|lent: u32, _: Status| {
            assert_ne!(lent, 3, "the handler's own")
        }));
        let mut door = SharedDoor::new(table::<2>(), h).expect("unclaimed");
        let lease = door.lend(3).expect("a slot");
        let ctx = Ctx(door.context(&lease));
        assert!(door.settle(lease, 0).is_ok());
        thread::spawn(move || fire::<_, 2>(h, ctx))
            .join()
            .expect("the panic stayed in the table");
        assert!(matches!(door.lend(1), Err(SubmitError::Poisoned(1))));
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| door.resurface()));
        assert!(caught.is_err(), "resumed on the consumer's thread");
    });
}
