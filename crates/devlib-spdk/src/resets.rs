//! A controller's resets, as this crate made them, and the epoch that judges a software abort
//! (the `spdk_reset` protocol's rule 2). Its own file, with no other dependency, so that the
//! loom model (`tests/loom`) and the benchmark (`tests/bench`) compile it as it is.
//!
//! The quiesce (the `spdk_reset_quiesce` spec, P-bb): a post holds its pair's word from its
//! read of the reset count through the submission ([`Resets::stamp`]), and a poll holds it
//! through the poll ([`Resets::enter`]); a resetting drain sets `beginning` before the count
//! moves, waits for every registered pair's word ([`Resets::begin`]), and keeps `beginning`
//! set until the epoch is stored ([`Resets::quiet`]) or the reset failed
//! ([`Resets::failed`]). So no command stamped before a reset is submitted after it, and no
//! pair submits or polls while `spdk_nvme_ctrlr_reset` runs: its software aborts reach only
//! commands its epoch covers. The epoch is stored only by a call that read `RDY = 0` itself:
//! resets never nest (`resetting`). A submit touches its own pair's word, on its own cache
//! line, and only reads the controller's; the reset, the cold path, visits every pair.
//!
//! The owner's rule (Option B): the program's code that runs where a reset could wait for this
//! thread does not touch another pair of the controller. That code is a handler (it runs
//! inside its pair's submit or poll, under the pair's word), a callback under the admin queue,
//! and a callback inside the reset's own call. Each of these marks its thread
//! ([`Resets::mark`]), and a hold of another pair of the controller under a mark is refused
//! ([`InHandler`]), never waited: cross-pair work goes back to the poll loop. A mark is written
//! where such code starts and ends, not per submit; a submit only reads the marks.

use core::cell::Cell;
use core::marker::PhantomData;
use core::ptr;

#[cfg(loom)]
use loom::hint::spin_loop;
#[cfg(loom)]
use loom::sync::atomic::{AtomicBool, AtomicU64, Ordering, fence};
#[cfg(loom)]
use loom::sync::{Arc, Mutex};
#[cfg(loom)]
use loom::thread::yield_now;

#[cfg(not(loom))]
use core::hint::spin_loop;
#[cfg(not(loom))]
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering, fence};
#[cfg(not(loom))]
use std::sync::{Arc, Mutex};
#[cfg(not(loom))]
use std::thread::yield_now;

/// How many marks a thread may hold at once: nested handlers of pairs of different
/// controllers, and the admin queue or a reset of each.
const MARKS: usize = 8;

#[cfg(not(loom))]
std::thread_local! {
    /// This thread's marks: a controller (its `Resets`' address) and the pair whose handler
    /// runs (its word's address), or 0 for the admin queue or a reset; `(0, 0)` is free.
    static MARKED: Cell<[(usize, usize); MARKS]> = const { Cell::new([(0, 0); MARKS]) };
    /// How many of them are taken: a submit with none reads this one word, not the slots.
    static TAKEN: Cell<usize> = const { Cell::new(0) };
}
#[cfg(loom)]
loom::thread_local! {
    static MARKED: Cell<[(usize, usize); MARKS]> = Cell::new([(0, 0); MARKS]);
    static TAKEN: Cell<usize> = Cell::new(0);
}

/// A hold refused: this thread is inside a handler of another pair of the same controller, a
/// callback under its admin queue, or its reset.
#[derive(Debug)]
pub(crate) struct InHandler;

/// A mark on this thread, cleared on drop. Not `Send`: it names this thread's slot.
#[must_use]
pub(crate) struct Mark {
    slot: usize,
    _thread: PhantomData<*const ()>,
}

impl Drop for Mark {
    fn drop(&mut self) {
        MARKED.with(|marked| {
            let mut all = marked.get();
            all[self.slot] = (0, 0);
            marked.set(all);
        });
        TAKEN.with(|taken| taken.set(taken.get() - 1));
    }
}

/// Spins a little, then yields: a pinned `SCHED_FIFO` waiter must let the thread it waits for
/// run on the same CPU.
fn back_off(spins: &mut u32) {
    *spins = spins.saturating_add(1);
    if *spins < 64 {
        spin_loop();
    } else {
        yield_now();
    }
}

/// A pair's own word: set while the pair stamps and submits. On a cache line of its own, so
/// that no other pair's submit shares it.
#[derive(Debug, Default)]
#[repr(align(128))]
struct Submitting(AtomicBool);

/// A pair's registration with its controller's [`Resets`], for [`Resets::stamp`].
#[derive(Debug)]
pub(crate) struct PairWord(Arc<Submitting>);

impl PairWord {
    fn addr(&self) -> usize {
        Arc::as_ptr(&self.0).addr()
    }
}

/// How many resets were started, and the last whose `CSTS.RDY = 0` was read (the epoch). A
/// command is stamped with [`started`](Self::started) at its submit; a software abort of it is
/// the controller's word when [`covers`](Self::covers) its stamp.
#[derive(Debug, Default)]
pub(crate) struct Resets {
    started: AtomicU64,
    read: AtomicU64,
    /// Set from before a reset's count moves until its epoch is stored or it failed: a post or
    /// a poll waits before it begins.
    beginning: AtomicBool,
    /// Set from a reset's begin to its end: `begin` refuses a second, never nesting one.
    resetting: AtomicBool,
    /// Every live pair's word, for a reset's begin to wait on.
    pairs: Mutex<Vec<Arc<Submitting>>>,
}

/// A post's or a poll's hold: no reset begins until it is dropped, after the submit or poll.
/// Not `Send`: only the pair's thread sets and clears its word.
#[must_use]
pub(crate) struct Hold<'a> {
    /// The word to clear at the drop: `None` for a hold taken inside another of the same pair
    /// (a handler's submit inside a poll), which the outer hold clears.
    word: Option<&'a AtomicBool>,
    _thread: PhantomData<*const ()>,
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        if let Some(word) = self.word {
            word.store(false, Ordering::Release);
        }
    }
}

impl Resets {
    fn addr(&self) -> usize {
        ptr::from_ref(self).addr()
    }

    /// Registers a new pair: its word, which [`begin`](Self::begin) waits on from here.
    pub(crate) fn register(&self) -> PairWord {
        let word = Arc::new(Submitting::default());
        self.pairs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(Arc::clone(&word));
        PairWord(word)
    }

    /// Forgets a pair that will submit no more.
    /// How many pairs are registered.
    #[cfg(test)]
    pub(crate) fn registered(&self) -> usize {
        self.pairs.lock().expect("unpoisoned").len()
    }

    pub(crate) fn unregister(&self, word: &PairWord) {
        self.pairs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|other| !Arc::ptr_eq(other, &word.0));
    }

    /// Marks this thread while the answer lives: running `pair`'s handler, or (`None`) holding
    /// the admin queue or running a reset.
    ///
    /// # Panics
    ///
    /// With more than eight marks on the thread at once.
    pub(crate) fn mark(&self, pair: Option<&PairWord>) -> Mark {
        let entry = (self.addr(), pair.map_or(0, PairWord::addr));
        MARKED.with(|marked| {
            let mut all = marked.get();
            let slot = all
                .iter()
                .position(|&taken| taken == (0, 0))
                .expect("at most eight nested handlers, admin queues and resets on a thread");
            all[slot] = entry;
            marked.set(all);
            TAKEN.with(|taken| taken.set(taken.get() + 1));
            Mark {
                slot,
                _thread: PhantomData,
            }
        })
    }

    /// Whether a mark on this thread refuses a hold of `pair` (`None`: any hold, as a reset
    /// asks): a mark of this controller that is not `pair`'s own handler.
    pub(crate) fn refuses(&self, pair: Option<&PairWord>) -> bool {
        if TAKEN.with(Cell::get) == 0 {
            return false;
        }
        let (here, own) = (self.addr(), pair.map(PairWord::addr));
        MARKED.with(|marked| {
            marked
                .get()
                .iter()
                .any(|&(at, of)| at == here && Some(of) != own)
        })
    }

    /// A post's stamp, and the hold its submit is made under: [`enter`](Self::enter), then the
    /// count read. `Relaxed`: `beginning`'s `Release` at a reset's end and `enter`'s `Acquire`
    /// of it carry the count (loom passes every model with it).
    pub(crate) fn stamp<'a>(&self, word: &'a PairWord) -> Result<(u64, Hold<'a>), InHandler> {
        let held = self.enter(word)?;
        Ok((self.started.load(Ordering::Relaxed), held))
    }

    /// A hold of the pair's word, for a submit or a poll: the pair's word is set, a
    /// sequentially consistent fence, then the controller's `beginning` read (against
    /// `begin`'s store of `beginning`, its fence and its read of the word: of the two, at
    /// least one sees the other's store); while a reset begins the post steps back and waits.
    /// A reset that began earlier has counted its generation and stored its epoch before
    /// clearing `beginning` (`Release`), which this read of it (`Acquire`) sees.
    ///
    /// Refused [`InHandler`] under a mark of this controller that is not this pair's handler.
    pub(crate) fn enter<'a>(&self, word: &'a PairWord) -> Result<Hold<'a>, InHandler> {
        let own = &word.0.0;
        // Only the pair's own thread sets its word: set, it is this thread's outer hold.
        if own.load(Ordering::Relaxed) {
            return Ok(Hold {
                word: None,
                _thread: PhantomData,
            });
        }
        if self.refuses(Some(word)) {
            return Err(InHandler);
        }
        let mut spins = 0_u32;
        loop {
            own.store(true, Ordering::Relaxed);
            fence(Ordering::SeqCst);
            if !self.beginning.load(Ordering::Acquire) {
                break;
            }
            own.store(false, Ordering::Release);
            // A reset runs for as long as the controller takes to come back.
            while self.beginning.load(Ordering::Acquire) {
                back_off(&mut spins);
            }
        }
        Ok(Hold {
            word: Some(own),
            _thread: PhantomData,
        })
    }

    /// How many resets were started: a command's stamp.
    pub(crate) fn started(&self) -> u64 {
        self.started.load(Ordering::Acquire)
    }

    /// The epoch: the generation of the last reset whose `CSTS.RDY = 0` was read. `Acquire`,
    /// against [`quiet`](Self::quiet)'s `Release`.
    pub(crate) fn read(&self) -> u64 {
        self.read.load(Ordering::Acquire)
    }

    /// Whether a reset read quiet covers a command stamped `stamp`: one began after the
    /// command was submitted, and its `RDY = 0` was read.
    pub(crate) fn covers(&self, stamp: u64) -> bool {
        stamp < self.read()
    }

    /// A reset begins: `None` while another is under way (a reset is never nested). Else it
    /// sets `beginning`, waits for every pair's word to clear (each post submitted and each
    /// poll returned, `Acquire` against the hold's `Release`) and counts the generation,
    /// leaving `beginning` set: no pair submits or polls until the reset ends with
    /// [`quiet`](Self::quiet) or [`failed`](Self::failed). Its generation.
    ///
    /// The words are copied and the lock dropped before the wait, so that a pair made or
    /// dropped meanwhile does not wait on the lock: one registered after the copy makes its
    /// first hold after `beginning` was stored and fenced, so it waits on `beginning`.
    ///
    /// The caller holds no pair's word (it is not inside a submit or a poll): it would wait
    /// for itself.
    pub(crate) fn begin(&self) -> Option<u64> {
        if self
            .resetting
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return None;
        }
        self.beginning.store(true, Ordering::Relaxed);
        fence(Ordering::SeqCst);
        let words: Vec<Arc<Submitting>> = self
            .pairs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let mut spins = 0_u32;
        for word in &words {
            while word.0.load(Ordering::Acquire) {
                back_off(&mut spins);
            }
        }
        // Relaxed: `beginning`'s clear at the reset's end carries it to every later post.
        let generation = self.started.fetch_add(1, Ordering::Relaxed) + 1;
        Some(generation)
    }

    /// As [`begin`](Self::begin), but while another reset is under way it waits for that one
    /// to end, then begins its own.
    pub(crate) fn begin_after_others(&self) -> u64 {
        let mut spins = 0_u32;
        loop {
            if let Some(generation) = self.begin() {
                return generation;
            }
            while self.resetting.load(Ordering::Acquire) {
                back_off(&mut spins);
            }
        }
    }

    /// Reset `generation` read `CSTS.RDY = 0` itself. `Release`: a poster that loads the
    /// epoch with `Acquire` and finds it covering sees everything the resetting thread did
    /// before. Then `beginning` is cleared (`Release`, after the store): posts and polls go
    /// on. The reset is over.
    pub(crate) fn quiet(&self, generation: u64) {
        self.read.fetch_max(generation, Ordering::Release);
        self.end();
    }

    /// The reset begun last failed: no epoch is stored; posts and polls go on, and the reset
    /// is over.
    pub(crate) fn failed(&self) {
        self.end();
    }

    fn end(&self) {
        self.beginning.store(false, Ordering::Release);
        self.resetting.store(false, Ordering::Release);
    }
}

#[cfg(all(test, not(loom)))]
mod tests {
    use super::{Ordering, Resets};

    #[test]
    fn a_reset_is_never_nested_and_each_end_lets_the_next_begin() {
        let resets = Resets::default();
        assert_eq!(resets.begin(), Some(1));
        assert_eq!(resets.begin(), None, "one under way");
        resets.quiet(1);
        assert_eq!((resets.read(), resets.begin()), (1, Some(2)));
        resets.failed();
        assert_eq!((resets.read(), resets.begin()), (1, Some(3)));
    }

    #[test]
    fn a_post_stamps_the_resets_begun_and_a_pair_leaves_when_unregistered() {
        let resets = Resets::default();
        let word = resets.register();
        let (stamp, held) = resets.stamp(&word).expect("no mark");
        drop(held);
        assert_eq!(stamp, 0);
        assert_eq!(resets.begin(), Some(1));
        resets.quiet(1);
        assert_eq!(resets.stamp(&word).expect("no mark").0, 1);
        resets.unregister(&word);
        assert!(resets.pairs.lock().expect("unpoisoned").is_empty());
    }

    #[test]
    fn a_reset_holds_every_pair_until_its_epoch_is_stored() {
        let resets = Resets::default();
        assert_eq!(resets.begin(), Some(1));
        assert!(
            resets.beginning.load(Ordering::Relaxed),
            "held through the call"
        );
        resets.quiet(1);
        assert!(
            !resets.beginning.load(Ordering::Relaxed),
            "released after the epoch"
        );
        assert_eq!(resets.begin(), Some(2));
        resets.failed();
        assert!(
            !resets.beginning.load(Ordering::Relaxed),
            "released by a failure"
        );
    }

    #[test]
    fn a_handler_submits_to_its_own_pair_and_is_refused_every_other_pair_of_the_controller() {
        let resets = Resets::default();
        let (p, q) = (resets.register(), resets.register());
        let poll = resets.enter(&p).expect("no mark");
        let handler = resets.mark(Some(&p));
        let (_, submit) = resets.stamp(&p).expect("its own pair");
        drop(submit);
        assert!(
            p.0.0.load(Ordering::Relaxed),
            "the poll still holds the pair"
        );
        assert!(
            resets.stamp(&q).is_err(),
            "a submit to another pair is refused"
        );
        assert!(
            resets.enter(&q).is_err(),
            "a poll of another pair is refused"
        );
        assert!(resets.refuses(None), "and a reset, a make or a free");
        let other = Resets::default();
        let r = other.register();
        assert!(
            other.stamp(&r).is_ok(),
            "another controller's pair is not refused"
        );
        drop(handler);
        drop(poll);
        assert!(!resets.refuses(None));
        let admin = resets.mark(None);
        assert!(
            resets.enter(&p).is_err(),
            "under the admin queue every pair is refused"
        );
        drop(admin);
        assert!(resets.enter(&p).is_ok());
    }

    #[test]
    fn a_pair_made_or_dropped_while_a_reset_waits_does_not_wait_on_the_registry() {
        use std::sync::Arc;
        use std::thread;
        use std::time::Duration;

        let resets = Arc::new(Resets::default());
        let p = resets.register();
        let poll = resets.enter(&p).expect("no mark");
        let reset = {
            let resets = Arc::clone(&resets);
            thread::spawn(move || {
                let generation = resets.begin().expect("none under way");
                resets.quiet(generation);
            })
        };
        // The reset is waiting for `p` (held here): a make and a drop go through.
        while !resets.beginning.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(1));
        }
        let q = resets.register();
        resets.unregister(&q);
        drop(poll);
        reset.join().expect("the reset");
        assert_eq!(resets.read(), 1);
    }

    #[test]
    fn a_second_reset_waits_for_the_first_and_then_makes_its_own() {
        use std::sync::Arc;
        use std::thread;

        let resets = Arc::new(Resets::default());
        let first = resets.begin().expect("none under way");
        let second = {
            let resets = Arc::clone(&resets);
            thread::spawn(move || {
                let generation = resets.begin_after_others();
                resets.quiet(generation);
                generation
            })
        };
        resets.quiet(first);
        assert_eq!(second.join().expect("the second"), 2);
        assert_eq!(resets.read(), 2);
    }
}
