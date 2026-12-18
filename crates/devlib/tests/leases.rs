//! The lease table at run time, over the mock library: each lease ends exactly once on every
//! path, the refusals, a contained panic, a callback at an undeclared door. Run natively and
//! under Miri with strict provenance.

use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use devlib::__private::fixtures::lease::mock::{ABORTED, ENOMEM, ENXIO, OK};
use devlib::__private::fixtures::lease::{Controller, Pair, Within, Wq};
use devlib::lease::{Inline, Leases, Ledger, Status, SubmitError};

/// A lent buffer's token. Its drop is recorded; a second drop of one id fails the test.
struct Buf {
    id: u32,
    drops: Rc<RefCell<Vec<u32>>>,
}
impl Drop for Buf {
    fn drop(&mut self) {
        self.drops.borrow_mut()[self.id as usize] += 1;
    }
}
struct Bufs(Rc<RefCell<Vec<u32>>>);
impl Bufs {
    fn new(n: usize) -> Self {
        Self(Rc::new(RefCell::new(vec![0; n])))
    }
    fn buf(&self, id: u32) -> Buf {
        Buf {
            id,
            drops: self.0.clone(),
        }
    }
    /// Every buffer made was dropped exactly once.
    fn each_once(&self) {
        assert!(
            self.0.borrow().iter().all(|&n| n == 1),
            "drops per id: {:?}",
            self.0.borrow()
        );
    }
}

#[test]
fn a_poll_runs_each_handler_once() {
    let bufs = Bufs::new(4);
    let ctrlr = Controller::attach();
    let seen = RefCell::new(Vec::new());
    let mut on_done =
        |b: Buf, s: Status, _: &mut Within<'_, Buf, 8>| seen.borrow_mut().push((b.id, s.0));
    let l = {
        let mut pair = Pair::new(&ctrlr, Leases::<Buf, 8>::new(), 64);
        for id in 0..4 {
            pair.read(bufs.buf(id), &mut on_done).unwrap();
        }
        assert_eq!(seen.borrow().len(), 0);
        assert_eq!(pair.outstanding(), 4);
        assert_eq!(pair.poll(0, &mut on_done), 4);
        assert_eq!(pair.outstanding(), 0);
        pair.finish()
    };
    assert_eq!(*seen.borrow(), [(0, OK), (1, OK), (2, OK), (3, OK)]);
    if Ledger::COUNTED {
        assert_eq!(
            (
                l.lent,
                l.returned,
                l.abandoned,
                l.stray,
                l.undeclared,
                l.out
            ),
            (4, 4, 0, 0, 0, 0)
        );
    }
    bufs.each_once();
}

#[test]
fn callbacks_inside_a_submit_after_a_reset_are_delivered_there() {
    let bufs = Bufs::new(4);
    let ctrlr = Controller::attach();
    let seen = RefCell::new(Vec::new());
    let mut on_done =
        |b: Buf, s: Status, _: &mut Within<'_, Buf, 8>| seen.borrow_mut().push((b.id, s.0));
    let mut pair = Pair::new(&ctrlr, Leases::<Buf, 8>::new(), 64);
    for id in 0..3 {
        pair.read(bufs.buf(id), &mut on_done).unwrap();
    }
    pair.reset();
    assert_eq!(seen.borrow().len(), 0, "the reset itself runs nothing");
    // No poll since the reset. The fourth submit runs the three callbacks inside itself.
    match pair.read(bufs.buf(3), &mut on_done) {
        Err(SubmitError::Refused { code, lent }) => {
            assert_eq!(code, ENXIO);
            assert_eq!(lent.id, 3, "the refused submit hands its buffer back");
        }
        other => panic!("{:?}", other.map_err(|_| "another refusal")),
    }
    assert_eq!(*seen.borrow(), [(0, ABORTED), (1, ABORTED), (2, ABORTED)]);
    assert_eq!(
        pair.ledger().undeclared,
        0,
        "the submit is a declared dispatch point"
    );
    let l = pair.finish();
    if Ledger::COUNTED {
        assert_eq!(
            (l.lent, l.returned, l.refused_back, l.abandoned, l.out),
            (4, 3, 1, 0, 0)
        );
    }
    bufs.each_once();
}

#[test]
fn a_handler_that_submits_is_never_re_entered() {
    let bufs = Bufs::new(6);
    let ctrlr = Controller::attach();
    let (inside, deepest, ran) = (Cell::new(0u32), Cell::new(0u32), Cell::new(0u32));
    let next_id = Cell::new(3u32);
    let mut on_done = |b: Buf, _: Status, within: &mut Within<'_, Buf, 8>| {
        inside.set(inside.get() + 1);
        deepest.set(deepest.get().max(inside.get()));
        ran.set(ran.get() + 1);
        if b.id < 3 {
            // A submit from inside the callback. The mock completes the first of these before
            // the submit returns (a completion inside a submit inside a callback inside a poll).
            let id = next_id.replace(next_id.get() + 1);
            within
                .read(Buf {
                    id,
                    drops: b.drops.clone(),
                })
                .map_err(|_| ())
                .unwrap();
        }
        inside.set(inside.get() - 1);
    };
    let mut pair = Pair::new(&ctrlr, Leases::<Buf, 8>::new(), 64);
    for id in 0..3 {
        pair.read(bufs.buf(id), &mut on_done).unwrap();
    }
    pair.inline_next();
    assert_eq!(
        pair.poll(0, &mut on_done),
        5,
        "the mock ran five callbacks in its own loop"
    );
    assert_eq!(
        ran.get(),
        6,
        "three first, three submitted from inside (one of them inline)"
    );
    assert_eq!(
        deepest.get(),
        1,
        "nested arrivals were queued and run after, not inside"
    );
    let l = pair.finish();
    if Ledger::COUNTED {
        assert_eq!((l.lent, l.returned, l.abandoned, l.out), (6, 6, 0, 0));
    }
    bufs.each_once();
}

#[test]
fn a_completion_inside_its_own_submit_is_delivered() {
    let bufs = Bufs::new(1);
    let ctrlr = Controller::attach();
    let ran = Cell::new(0);
    let mut on_done = |_: Buf, _: Status, _: &mut Within<'_, Buf, 8>| ran.set(ran.get() + 1);
    let mut pair = Pair::new(&ctrlr, Leases::<Buf, 8>::new(), 64);
    pair.inline_next();
    pair.read(bufs.buf(0), &mut on_done).unwrap();
    assert_eq!(ran.get(), 1);
    drop(pair);
    bufs.each_once();
}

#[test]
fn an_owner_dropped_with_commands_out_reclaims_each_once() {
    let bufs = Bufs::new(8);
    let ctrlr = Controller::attach();
    // By drop: no handler exists, so the aborted completions are reclaimed, not delivered.
    let ran = Cell::new(0);
    let mut on_done = |_: Buf, _: Status, _: &mut Within<'_, Buf, 8>| ran.set(ran.get() + 1);
    let mut pair = Pair::new(&ctrlr, Leases::<Buf, 8>::new(), 64);
    for id in 0..4 {
        pair.read(bufs.buf(id), &mut on_done).unwrap();
    }
    let l = pair.finish();
    assert_eq!(ran.get(), 0);
    if Ledger::COUNTED {
        assert_eq!((l.lent, l.returned, l.abandoned, l.out), (4, 0, 4, 0));
    }

    // By `close`: the handler is told of each, aborted.
    let seen = RefCell::new(Vec::new());
    let mut on_done =
        |b: Buf, s: Status, _: &mut Within<'_, Buf, 8>| seen.borrow_mut().push((b.id, s.0));
    let mut pair = Pair::new(&ctrlr, Leases::<Buf, 8>::new(), 64);
    for id in 4..8 {
        pair.read(bufs.buf(id), &mut on_done).unwrap();
    }
    let l = pair.close(&mut on_done);
    assert_eq!(
        *seen.borrow(),
        [(4, ABORTED), (5, ABORTED), (6, ABORTED), (7, ABORTED)]
    );
    if Ledger::COUNTED {
        assert_eq!((l.lent, l.returned, l.abandoned, l.out), (4, 4, 0, 0));
    }
    bufs.each_once();
}

#[test]
fn a_command_never_called_back_is_reclaimed_at_the_end() {
    let bufs = Bufs::new(2);
    let ctrlr = Controller::attach();
    let ran = Cell::new(0);
    let mut on_done = |_: Buf, _: Status, _: &mut Within<'_, Buf, 8>| ran.set(ran.get() + 1);
    let mut pair = Pair::new(&ctrlr, Leases::<Buf, 8>::new(), 64);
    pair.lose_next();
    pair.read(bufs.buf(0), &mut on_done).unwrap(); // the library takes it and forgets it
    pair.read(bufs.buf(1), &mut on_done).unwrap();
    assert_eq!(pair.poll(0, &mut on_done), 1);
    assert_eq!((ran.get(), pair.outstanding()), (1, 1));
    let l = pair.close(&mut on_done); // the free does not call it back either
    assert_eq!(ran.get(), 1);
    if Ledger::COUNTED {
        assert_eq!((l.lent, l.returned, l.abandoned, l.out), (2, 1, 1, 0));
    }
    bufs.each_once();
}

#[test]
fn a_refused_submit_hands_the_buffer_back() {
    let bufs = Bufs::new(6);
    let ctrlr = Controller::attach();
    let mut on_done = |_: Buf, _: Status, _: &mut Within<'_, Buf, 2>| {};
    // The library is full (its depth is 2; the table has room).
    let mut on_done8 = |_: Buf, _: Status, _: &mut Within<'_, Buf, 8>| {};
    let mut pair = Pair::new(&ctrlr, Leases::<Buf, 8>::new(), 2);
    pair.read(bufs.buf(0), &mut on_done8).unwrap();
    pair.read(bufs.buf(1), &mut on_done8).unwrap();
    assert!(matches!(pair.read(bufs.buf(2), &mut on_done8),
        Err(SubmitError::Refused { code: ENOMEM, lent }) if lent.id == 2));
    drop(pair);
    // The table is full (2 slots; the library has room).
    let mut pair = Pair::new(&ctrlr, Leases::<Buf, 2>::new(), 64);
    pair.read(bufs.buf(3), &mut on_done).unwrap();
    pair.read(bufs.buf(4), &mut on_done).unwrap();
    assert!(
        matches!(pair.read(bufs.buf(5), &mut on_done), Err(SubmitError::Full(lent)) if lent.id == 5)
    );
    drop(pair);
    bufs.each_once();
}

#[test]
fn a_panic_in_a_handler_is_contained_and_resurfaces_at_the_dispatch_point() {
    let bufs = Bufs::new(5);
    let ctrlr = Controller::attach();
    let ran = Cell::new(0);
    let mut on_done = |b: Buf, _: Status, _: &mut Within<'_, Buf, 8>| {
        ran.set(ran.get() + 1);
        assert_ne!(b.id, 1, "the handler's own assertion");
    };
    let mut pair = Pair::new(&ctrlr, Leases::<Buf, 8>::new(), 64);
    for id in 0..4 {
        pair.read(bufs.buf(id), &mut on_done).unwrap();
    }
    // The panic does not cross the library's frame: the mock finishes its loop (4 callbacks),
    // and the panic comes out of `poll` afterwards, as an ordinary unwind.
    // SAFETY: the pair is live, and the mock's state is all `Cell`s.
    let polls_before = unsafe { &*pair.as_ptr() }.polls.get();
    let caught = catch_unwind(AssertUnwindSafe(|| pair.poll(0, &mut on_done)));
    let message = *caught.unwrap_err().downcast::<String>().unwrap();
    assert!(message.contains("the handler's own assertion"), "{message}");
    // SAFETY: as above.
    let polls_after = unsafe { &*pair.as_ptr() }.polls.get();
    assert_eq!(
        polls_after,
        polls_before + 1,
        "the library returned normally"
    );
    assert_eq!(ran.get(), 2, "no handler runs after the panic");
    assert_eq!(pair.outstanding(), 0, "the library gave all four back");
    // Poisoned: no more work is taken, and the value comes back.
    assert!(
        matches!(pair.read(bufs.buf(4), &mut on_done), Err(SubmitError::Poisoned(lent)) if lent.id == 4)
    );
    let l = pair.finish();
    if Ledger::COUNTED {
        assert_eq!((l.lent, l.returned, l.abandoned, l.out), (4, 2, 2, 0));
    }
    bufs.each_once();
}

#[test]
fn a_second_callback_for_one_command_is_counted_and_touches_nothing() {
    let bufs = Bufs::new(2);
    let ctrlr = Controller::attach();
    let ran = Cell::new(0);
    let mut on_done = |_: Buf, _: Status, _: &mut Within<'_, Buf, 8>| ran.set(ran.get() + 1);
    let mut pair = Pair::new(&ctrlr, Leases::<Buf, 8>::new(), 64);
    pair.read(bufs.buf(0), &mut on_done).unwrap();
    pair.read(bufs.buf(1), &mut on_done).unwrap();
    pair.twice_next();
    pair.poll(0, &mut on_done);
    assert_eq!(ran.get(), 2);
    if Ledger::COUNTED {
        assert_eq!(pair.ledger().stray, 1);
    }
    drop(pair);
    bufs.each_once();
}

#[test]
fn a_callback_at_an_undeclared_door_fails_a_checked_build() {
    let bufs = Bufs::new(4);
    let ctrlr = Controller::attach();
    let seen = RefCell::new(Vec::new());
    let mut on_done =
        |b: Buf, s: Status, _: &mut Within<'_, Buf, 8>| seen.borrow_mut().push((b.id, s.0));
    let mut pair = Pair::new(&ctrlr, Leases::<Buf, 8>::new(), 64);
    for id in 0..3 {
        pair.read(bufs.buf(id), &mut on_done).unwrap();
    }
    pair.reset();
    // The row whose doc says "its callback runs in a later poll". The three arrivals inside
    // it are counted, and wait.
    let answer = pair.read_declared_quiet(bufs.buf(3)).map_err(|_| ());
    assert_eq!(answer, Err(()));
    assert_eq!(pair.ledger().undeclared, 3);
    assert_eq!(seen.borrow().len(), 0);
    // The next dispatch point delivers them, and then a checked build fails it.
    let polled = catch_unwind(AssertUnwindSafe(|| pair.poll(0, &mut on_done)));
    assert_eq!(*seen.borrow(), [(0, ABORTED), (1, ABORTED), (2, ABORTED)]);
    if cfg!(debug_assertions) {
        let message = *polled.unwrap_err().downcast::<String>().unwrap();
        assert!(
            message.contains("since its last dispatch point"),
            "{message}"
        );
    } else {
        assert!(polled.is_ok());
    }
    drop(pair);
    bufs.each_once();
}

type Handler = fn(Buf, Status, &mut Within<'_, Buf, 8>);
thread_local! {
    /// A shared holder a callback can reach: the `Rc<RefCell<Option<QueuePair>>>` a program would keep.
    static HOLDER: RefCell<Option<Pair<'static, Buf, Inline<Handler>, 8>>> = const { RefCell::new(None) };
    static TRIED: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
}
fn takes_its_pair(_: Buf, _: Status, _: &mut Within<'_, Buf, 8>) {
    let (tried, refused) = TRIED.get();
    // Safe code: try to take the pair out of its holder, to drop it.
    let got = HOLDER.with(|h| {
        h.try_borrow_mut()
            .map(|mut pair| drop(pair.take()))
            .is_err()
    });
    TRIED.set((tried + 1, refused + u32::from(got)));
}

#[test]
fn a_shared_holder_cannot_give_a_callback_its_pair() {
    let bufs = Bufs::new(4);
    let ctrlr: &'static Controller = Box::leak(Box::new(Controller::attach()));
    let mut handler: Handler = takes_its_pair;
    HOLDER.set(Some(Pair::new(ctrlr, Leases::<Buf, 8>::new(), 64)));
    HOLDER.with(|h| {
        let mut held = h.borrow_mut();
        let pair = held.as_mut().unwrap();
        for id in 0..3 {
            pair.read(bufs.buf(id), &mut handler).unwrap();
        }
        // Inside the poll: the holder is borrowed, because a dispatch point takes `&mut`.
        pair.poll(0, &mut handler);
        // Inside a submit after a reset: the same.
        pair.read(bufs.buf(3), &mut handler).unwrap();
        pair.reset();
        let _ = pair.read(bufs.buf(3), &mut handler);
    });
    assert_eq!(
        TRIED.get(),
        (4, 4),
        "four callbacks tried to take the pair; four were refused"
    );
    drop(HOLDER.take());
    // SAFETY: the leaked controller, borrowed by nothing now.
    drop(unsafe { Box::from_raw(core::ptr::from_ref(ctrlr).cast_mut()) });
    // id 3 was made twice (one refused and handed back): count by hand.
    assert_eq!(*bufs.0.borrow(), [1, 1, 1, 2]);
}

/// Outside the rules (a raw copy of the owner, dropped inside its own callback), so not under
/// Miri: the aliasing is already undefined. The point is what the owner does: refuse and count.
#[test]
#[cfg_attr(miri, ignore)]
fn a_drop_inside_a_dispatch_point_is_refused() {
    let bufs = Bufs::new(2);
    let ctrlr = Controller::attach();
    let at = Cell::new(core::ptr::null_mut::<u64>());
    let mut on_done = |_: Buf, _: Status, _: &mut Within<'_, Buf, 8>| {
        // The closure cannot name its own type; `Pair`'s layout and drop do not depend on `H`.
        // SAFETY: none: this is the misuse under test.
        drop(unsafe { at.get().cast::<Pair<'_, Buf, Inline<Handler>, 8>>().read() });
    };
    let mut pair = Pair::new(&ctrlr, Leases::<Buf, 8>::new(), 64);
    pair.read(bufs.buf(0), &mut on_done).unwrap();
    pair.read(bufs.buf(1), &mut on_done).unwrap();
    at.set(core::ptr::from_mut(&mut pair).cast());
    let raw = at.get().cast::<Pair<'_, Buf, Inline<_>, 8>>();
    // SAFETY: none (see the test's doc).
    let polled = unsafe { (*raw).poll(0, &mut on_done) };
    assert_eq!(polled, 2, "the poll finished: no hang, no free under it");
    assert_eq!(pair.ledger().refused_drops, 2);
    drop(pair);
    bufs.each_once();
}

#[test]
fn the_polled_adapter_queues_in_the_lease_slots_and_pushes_back_at_submit() {
    let bufs = Bufs::new(6);
    let ctrlr = Controller::attach();
    type Never = fn(Buf, Status, &mut Within<'_, Buf, 2>);
    let mut pair =
        Pair::<_, Inline<Never>, 2>::new(&ctrlr, Leases::<Buf, 2>::new(), 64).into_polled();
    pair.read(bufs.buf(0)).unwrap();
    pair.read(bufs.buf(1)).unwrap();
    assert_eq!(pair.poll(0), 2);
    assert_eq!(pair.outstanding(), 0);
    // Both completions wait in their slots. Not drained, so a submit is refused, typed.
    assert!(matches!(pair.read(bufs.buf(2)), Err(SubmitError::Full(lent)) if lent.id == 2));
    let (first, status) = pair.next().unwrap();
    assert_eq!((first.id, status.0), (0, OK));
    drop(first);
    pair.read(bufs.buf(3)).unwrap();
    assert_eq!(pair.next().map(|(b, _)| b.id), Some(1));
    assert!(pair.next().is_none());
    // After a reset the submit runs the callbacks inside itself; here they only queue.
    pair.read(bufs.buf(4)).unwrap();
    pair.reset();
    assert!(matches!(pair.read(bufs.buf(5)), Err(SubmitError::Full(_))));
    assert_eq!(
        pair.next().map(|(b, s)| (b.id, s.0)),
        None,
        "refused before the library was called"
    );
    let l = pair.finish(); // 3 and 4 are out: the free gives them back, undrained, and the drop reclaims them
    if Ledger::COUNTED {
        assert_eq!(
            (l.lent, l.returned, l.abandoned, l.out, l.undeclared),
            (4, 2, 2, 0, 0)
        );
    }
    assert_eq!(*bufs.0.borrow(), [1, 1, 1, 1, 1, 1]);
}

#[test]
fn a_polled_library_uses_the_same_lease_with_a_number_for_its_context() {
    let bufs = Bufs::new(8);
    let mut wq = Wq::new(Leases::<Buf, 8>::new());
    for id in 0..3 {
        wq.post(bufs.buf(id)).unwrap();
    }
    assert_eq!(wq.poll(), 3);
    let ids: Vec<_> = core::iter::from_fn(|| wq.next())
        .map(|(b, _)| b.id)
        .collect();
    assert_eq!(ids, [0, 1, 2]);
    // A key the library answers a second time names an ended lease: refused by generation.
    wq.again(0); // slot 0, generation 0: ended above
    wq.post(bufs.buf(3)).unwrap(); // takes a slot again, a later generation
    assert_eq!(wq.poll(), 2);
    if Ledger::COUNTED {
        assert_eq!(wq.ledger().stray, 1);
    }
    assert_eq!(wq.next().map(|(b, _)| b.id), Some(3));
    assert!(wq.next().is_none());

    // The adapter the other way: a handler run inside the poll.
    let seen = RefCell::new(Vec::new());
    let mut on_done = |b: Buf, _: Status| seen.borrow_mut().push(b.id);
    let mut wq = wq.into_inline();
    wq.post(bufs.buf(4)).unwrap();
    wq.post(bufs.buf(5)).unwrap();
    assert_eq!(wq.poll(&mut on_done), 2);
    assert_eq!(*seen.borrow(), [4, 5]);

    // Destroyed with work out: the library never answers those keys; the owner ends the leases.
    wq.post(bufs.buf(6)).unwrap();
    wq.post(bufs.buf(7)).unwrap();
    let l = wq.finish();
    if Ledger::COUNTED {
        assert_eq!((l.lent, l.returned, l.abandoned, l.out), (8, 6, 2, 0));
    }
    bufs.each_once();
}

#[test]
fn a_parent_in_a_refcell_cannot_be_detached_by_a_callback() {
    let bufs = Bufs::new(2);
    let parent = RefCell::new(Some(Controller::attach()));
    let held = parent.borrow(); // the pair's borrow of its parent, through the cell
    let mut on_done = |_: Buf, _: Status, _: &mut Within<'_, Buf, 8>| {
        // Safe code: take the parent out to detach it. The cell is borrowed: this panics.
        if let Some(c) = parent.borrow_mut().take() {
            c.detach();
        }
    };
    let mut pair = Pair::new(held.as_ref().unwrap(), Leases::<Buf, 8>::new(), 64);
    pair.read(bufs.buf(0), &mut on_done).unwrap();
    pair.read(bufs.buf(1), &mut on_done).unwrap();
    let caught = catch_unwind(AssertUnwindSafe(|| pair.poll(0, &mut on_done)));
    assert!(
        caught.is_err(),
        "the refusal is the cell's panic, contained and resurfaced"
    );
    assert!(parent.try_borrow_mut().is_err(), "the parent was not taken");
    drop(pair);
    drop(held);
    assert!(parent.borrow().is_some());
    bufs.each_once();
}
