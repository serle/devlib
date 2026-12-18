//! The shapes a family's owner has around its door, over the core's own types, so that Miri
//! runs them under both borrow models: an owner's word kept for its trampolines across moves,
//! a close that watches its own door, a dispatch point whose call panics, and a key answered
//! again after its slot was lent anew.

use core::mem::ManuallyDrop;
use std::panic::{AssertUnwindSafe, catch_unwind};

use devlib::lease::{Anchor, Delivers, Door, Inside, Leases, Ledger, Status, handle_of, queued};

struct Hold(u32);

/// The shape of a queue whose trampoline needs a row of its owner's: a door, and a word on
/// the heap that the trampoline reaches through `handle_of`.
struct Queue {
    door: Door<u32, 4>,
    hold: Anchor<Hold>,
}

struct Mark;
impl Delivers<u32, Status, 4> for Mark {
    type Handler = Vec<u32>;
    fn deliver(handler: &mut Vec<u32>, lent: u32, _: Status, _: &Inside<'_, u32, 4>) {
        handler.push(lent);
    }
}

impl Queue {
    fn make(store: Leases<u32, 4>) -> Self {
        let hold = Anchor::new(Hold(7));
        let door = Door::new(store);
        door.set_handle(hold.as_ptr().cast());
        Self { door, hold }
    }

    /// A close whose destroy must read the door it is closing.
    fn close(mut self, handler: &mut Vec<u32>) -> Ledger {
        let ledger =
            self.door
                .close::<Mark>(handler, |door| assert_eq!(door.outstanding(), 0), |_, _| ());
        // SAFETY: the queue has ended, and is not used again.
        unsafe { self.hold.free() };
        ledger
    }

    fn reshaped(self) -> Self {
        let this = ManuallyDrop::new(self);
        // SAFETY: `this` is never used or dropped again.
        let door = unsafe { core::ptr::read(&raw const this.door) };
        // SAFETY: as the door's.
        let hold = unsafe { core::ptr::read(&raw const this.hold) };
        Self { door, hold }
    }

    /// The owner's word, read as a trampoline reads it: from a context.
    fn word(&self) -> u32 {
        let lease = self.door.lend(1).expect("a slot");
        let context = self.door.context(&lease);
        // SAFETY: a context of this table.
        let hold = unsafe { handle_of::<u32, Status, 4>(context) }.cast::<Hold>();
        // SAFETY: the owner's anchor, live.
        let word = unsafe { (*hold).0 };
        let _ = self.door.settle(lease, -1);
        word
    }
}

#[test]
fn a_close_reads_its_own_door() {
    let queue = Queue::make(Leases::<u32, 4>::new());
    let mut seen = Vec::new();
    let _ = queue.close(&mut seen);
}

#[test]
fn the_owners_word_is_read_from_a_context_after_the_owner_moved() {
    let queue = Queue::make(Leases::<u32, 4>::new());
    assert_eq!(queue.word(), 7);
    let mut queue = Box::new(queue.reshaped());
    assert_eq!(queue.word(), 7);
    assert!(queue.door.end(|| (), |_, _| ()));
    // SAFETY: the queue has ended.
    unsafe { queue.hold.free() };
}

/// A panic of the call itself (a handler's is contained before it gets there) leaves the
/// door as it was entered: no dispatch point running, no handler, and the owner can end.
#[test]
fn a_panic_of_the_call_leaves_the_door_closed() {
    let mut door = Door::new(Leases::<u32, 4>::new());
    let mut seen = Vec::new();
    let caught = catch_unwind(AssertUnwindSafe(|| {
        door.dispatch::<Mark, _>(&mut seen, |_| panic!("the call's own"))
    }));
    assert!(caught.is_err());
    assert!(!door.is_dispatching());
    let caught = catch_unwind(AssertUnwindSafe(|| door.turn(|_| panic!("the call's own"))));
    assert!(caught.is_err());
    assert!(!door.is_dispatching());
    let caught = catch_unwind(AssertUnwindSafe(|| {
        door.close::<Mark>(&mut seen, |_| panic!("the destroy's own"), |_, _| ())
    }));
    assert!(caught.is_err());
    assert!(!door.is_dispatching());
    assert!(
        door.end(|| (), |_, _| ()),
        "the owner's drop is not refused"
    );
    assert_eq!(door.ledger().refused_drops, 0);
}

/// A panic between a lease's start and its judgement, inside a dispatch point, leaves the
/// depth where the dispatch point found it.
#[test]
fn a_panic_between_lend_and_settle_is_undone_by_the_dispatch_point() {
    let mut door = Door::new(Leases::<u32, 4>::new());
    let caught = catch_unwind(AssertUnwindSafe(|| {
        door.turn(|door| {
            let _lease = door.lend(5).expect("a slot");
            panic!("the library's call, refused by a test's observer with a panic");
        })
    }));
    assert!(caught.is_err());
    assert!(!door.is_dispatching());
    let mut swept = Vec::new();
    assert!(door.end(|| (), |lent, _| swept.push(lent)));
    assert_eq!(swept, [5]);
}

/// An owner's end is refused inside its own dispatch point (a raw copy dropped inside its own
/// callback gets there) and accepted after it.
#[test]
fn an_end_inside_a_dispatch_point_is_refused_and_after_it_accepted() {
    let mut door = Door::new(Leases::<u32, 4>::new());
    let mut seen = Vec::new();
    door.dispatch::<Mark, _>(&mut seen, |door| {
        assert!(
            !door.end(|| (), |_, _| ()),
            "refused: a dispatch point is running"
        );
    });
    assert!(!door.is_dispatching());
    assert!(door.end(|| (), |_, _| ()));
}

/// A key answered a second time after its slot was lent again names the earlier lease, not
/// the one that is out: refused by its generation, and counted.
#[test]
fn a_key_answered_again_after_its_slot_was_lent_anew_is_refused() {
    let mut door = Door::new(Leases::<u32, 1>::new());
    let lease = door.lend(10).expect("a slot");
    let first = door.key(&lease);
    door.settle(lease, 0).expect("taken");
    assert!(door.arrive_key(first, Status(0)));
    assert_eq!(door.next(), Some((10, Status(0))));
    // The one slot is lent again: same index, a later generation.
    let lease = door.lend(11).expect("a slot");
    let second = door.key(&lease);
    door.settle(lease, 0).expect("taken");
    assert_ne!(first, second);
    assert!(
        !door.arrive_key(first, Status(-5)),
        "the first lease's key, answered twice"
    );
    assert_eq!(door.outstanding(), 1, "the lease that is out is untouched");
    assert!(door.next().is_none());
    if Ledger::COUNTED {
        assert_eq!(door.ledger().stray, 1);
    }
    assert!(door.arrive_key(second, Status(0)));
    assert_eq!(door.next(), Some((11, Status(0))));
    assert!(door.end(|| (), |_, _| ()));
}

/// A table with more than one slot: the index and the generation share the key, and a key
/// of another slot's generation is refused too.
#[test]
fn a_key_holds_its_slot_and_its_generation() {
    let mut door = Door::new(Leases::<u32, 4>::new());
    let mut keys = Vec::new();
    for round in 0..3_u32 {
        let lease = door.lend(round).expect("a slot");
        let key = door.key(&lease);
        door.settle(lease, 0).expect("taken");
        assert!(!keys.contains(&key), "no key is answered for two leases");
        keys.push(key);
        assert!(door.arrive_key(key, Status(0)));
        assert_eq!(door.next(), Some((round, Status(0))));
    }
    for key in keys {
        assert!(!door.arrive_key(key, Status(0)));
    }
    assert!(
        !door.arrive_key(u64::MAX, Status(0)),
        "no slot has that index"
    );
    assert!(door.end(|| (), |_, _| ()));
}

/// A slot's generation has at least 32 bits beside any index, and here 64: the one slot's
/// key is its generation, so 2^32 leases later the first key is still refused. Release build:
/// `--release -- --ignored`.
#[test]
#[ignore = "2^32 leases: about a minute in a release build"]
fn a_stale_key_is_refused_after_2_to_the_32_leases_of_its_slot() {
    let mut door = Door::new(Leases::<u64, 1>::new());
    let lease = door.lend(0).expect("a slot");
    let stale = door.key(&lease);
    door.settle(lease, 0).expect("taken");
    assert!(door.arrive_key(stale, Status(0)));
    let _ = door.next();
    for n in 1..(1_u64 << 32) {
        let lease = door.lend(n).expect("a slot");
        let key = door.key(&lease);
        door.settle(lease, 0).expect("taken");
        assert!(door.arrive_key(key, Status(0)));
        let _ = door.next();
    }
    let lease = door.lend(u64::MAX).expect("a slot");
    door.settle(lease, 0).expect("taken");
    assert!(
        !door.arrive_key(stale, Status(0)),
        "the stale key ends no other lease"
    );
    assert!(door.end(|| (), |_, _| ()));
}

/// A flush ends only the leases the owner picks, as if the device had answered them: the
/// shape of a completion queue whose one queue pair is destroyed while another lives on.
#[test]
fn a_flush_ends_the_picked_leases_and_no_other() {
    let mut door = Door::new(Leases::<u32, 4>::new());
    let mut keys = Vec::new();
    for lent in 0..4 {
        let lease = door.lend(lent).expect("a slot");
        keys.push((lease.slot(), door.key(&lease)));
        door.settle(lease, 0).expect("taken");
    }
    // Slots 1 and 3 belong to the pair that was destroyed.
    let flushed = door.flush(|slot| slot % 2 == 1, |_| Status(-5));
    assert_eq!(flushed, 2);
    assert_eq!(
        door.outstanding(),
        2,
        "the other pair's leases are still out"
    );
    let mut back = Vec::new();
    while let Some((lent, status)) = door.next() {
        back.push((lent, status.0));
    }
    back.sort_unstable();
    assert_eq!(back, [(1, -5), (3, -5)]);
    // A record of a flushed lease that turns up afterwards is stray; the others still land.
    let (_, late) = keys[1];
    assert!(!door.arrive_key(late, Status(0)));
    for (_, key) in [keys[0], keys[2]] {
        assert!(door.arrive_key(key, Status(0)));
    }
    assert_eq!(door.flush(|_| true, |_| Status(-5)), 0, "nothing is out");
    assert!(door.end(|| (), |_, _| ()));
}

/// A polled owner's completion that arrives outside every dispatch point is counted, and in
/// a checked build the owner's next poll fails: a polled owner holds its catalogue to its
/// word as an inline one does.
#[test]
fn a_polled_owners_undeclared_arrival_fails_its_next_turn() {
    let mut door = Door::new(Leases::<u32, 4>::new());
    let lease = door.lend(3).expect("a slot");
    let context = door.context(&lease);
    door.settle(lease, 0).expect("taken");
    // SAFETY: a context of this door's table, on its thread.
    unsafe { queued::<u32, Status, 4>(context, Status(0)) };
    if Ledger::COUNTED {
        assert_eq!(door.ledger().undeclared, 1);
    }
    let turned = catch_unwind(AssertUnwindSafe(|| door.turn(|_| ())));
    if cfg!(debug_assertions) {
        let message = *turned.unwrap_err().downcast::<String>().unwrap();
        assert!(
            message.contains("since its last dispatch point"),
            "{message}"
        );
    } else {
        assert!(turned.is_ok());
    }
    assert_eq!(door.next(), Some((3, Status(0))), "nothing was lost");
    assert!(door.end(|| (), |_, _| ()));
}
