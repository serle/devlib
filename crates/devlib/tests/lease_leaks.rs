//! An owner that never ended, over the mock library: its custody table, forgotten with it,
//! keeps the slots and what is out, so a completion the library still delivers lands in live
//! memory. Each test leaks on
//! purpose, so Miri runs this file with its leak check off.

use devlib::__private::fixtures::lease::mock;
use devlib::__private::fixtures::lease::{Controller, Pair, Within};
use devlib::lease::{Door, Leases, Status, queued};
use std::cell::Cell;
use std::rc::Rc;

/// A lent value that counts its drops.
struct Buf(Rc<Cell<u32>>);
impl Drop for Buf {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

/// The pair is forgotten with three reads out, and its table with it. The library still
/// has the pair, and whoever frees it runs the three callbacks: they find the slots where
/// they were, and nothing that was lent has been freed under the device.
#[test]
fn a_forgotten_owners_storage_outlives_the_librarys_callbacks() {
    let drops = Rc::new(Cell::new(0));
    let ctrlr = Controller::attach();
    let mut on_done = |_: Buf, _: Status, _: &mut Within<'_, Buf, 8>| {};
    let mut pair = Pair::new(&ctrlr, Leases::<Buf, 8>::new(), 64);
    for _ in 0..3 {
        pair.read(Buf(drops.clone()), &mut on_done).unwrap();
    }
    let raw = pair.as_ptr();
    assert_eq!(pair.ledger().out, 3);
    core::mem::forget(pair);
    assert_eq!(drops.get(), 0, "what the device still holds is not freed");
    // The library's object is destroyed by another route (a parent's detach): it runs the
    // callbacks of the three commands, with the contexts their submits gave it.
    // SAFETY: the pair is live and used by nothing else.
    unsafe { mock::mock_free(raw) };
    assert_eq!(
        drops.get(),
        0,
        "no handler is set: the values wait in the leaked slots"
    );
}

/// An owner whose end found the library's object still alive (its destroy failed) says so
/// with `keep`: the end sweeps nothing, the table stays held, and a completion the library
/// delivers afterwards, into the context its submit was given, lands in live memory.
#[test]
fn a_kept_end_leaves_the_slots_for_the_librarys_late_completion() {
    let drops = Rc::new(Cell::new(0));
    let door = Door::<Buf, 4, Status>::new(Leases::new());
    let lease = door.lend(Buf(drops.clone())).unwrap();
    let context = door.context(&lease);
    door.settle(lease, 0).unwrap();
    let ended = door.end(|| door.keep(), |_, _| panic!("a kept end sweeps nothing"));
    assert!(!ended, "a kept end is no end");
    assert_eq!(door.ledger().out, 1);
    drop(door);
    // The library completes the command late, into the slot its submit was given.
    // SAFETY: the context is of a table whose owner never ended, so its storage is kept.
    unsafe { queued::<Buf, Status, 4>(context, Status(0)) };
    assert_eq!(drops.get(), 0, "nothing that was lent was freed");
}
