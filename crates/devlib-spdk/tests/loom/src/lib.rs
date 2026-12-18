//! The loom model of a controller's reset epoch. Built only with `--cfg loom`.
#![cfg(loom)]

#[allow(dead_code, reason = "the model uses part of it")]
#[path = "../../../src/resets.rs"]
mod resets;

#[cfg(test)]
mod model {
    use loom::sync::Arc;
    use loom::sync::atomic::{AtomicBool, Ordering};
    use loom::thread;

    use super::resets::Resets;

    /// A poster stamps a command, a drain on another thread resets the controller (its effect
    /// stands for the device going quiet, written `Relaxed`) and stores the epoch; the poster's
    /// abort, judged covered by its stamp, sees the quiet the reset made. And a command stamped
    /// after the reset began is never covered by it.
    #[test]
    fn a_covered_abort_sees_everything_the_reset_did() {
        loom::model(|| {
            let resets = Arc::new(Resets::default());
            let quiet = Arc::new(AtomicBool::new(false));
            let drain = {
                let (resets, quiet) = (Arc::clone(&resets), Arc::clone(&quiet));
                thread::spawn(move || {
                    let generation = resets.begin().unwrap();
                    quiet.store(true, Ordering::Relaxed);
                    resets.quiet(generation);
                })
            };
            let stamp = resets.started();
            if resets.covers(stamp) {
                assert!(
                    quiet.load(Ordering::Relaxed),
                    "a covered abort saw the device before the reset's read"
                );
            }
            drain.join().unwrap();
            assert!(resets.covers(0), "the reset covers what came before it");
            let later = resets.started();
            assert!(!resets.covers(later), "and nothing stamped after it began");
        });
    }

    /// A post stamps and submits under its shared hold while a reset begins: a command
    /// stamped before the reset's generation was submitted before the reset began (the reset
    /// sees the submit), and one submitted after carries the new stamp.
    #[test]
    fn no_command_stamped_before_a_reset_is_submitted_after_it() {
        loom::model(|| {
            let resets = Arc::new(Resets::default());
            let submitted = Arc::new(AtomicBool::new(false));
            let reset = {
                let (resets, submitted) = (Arc::clone(&resets), Arc::clone(&submitted));
                thread::spawn(move || {
                    let generation = resets.begin().unwrap();
                    resets.quiet(generation);
                    (generation, submitted.load(Ordering::Relaxed))
                })
            };
            let word = resets.register();
            // The post as `Core::stamp` makes it: the stamp and its hold, then the submit.
            let (stamp, held) = resets.stamp(&word).unwrap();
            submitted.store(true, Ordering::Relaxed);
            drop(held);
            let (generation, saw) = reset.join().unwrap();
            if stamp < generation {
                assert!(saw, "a command stamped before the reset was submitted after it began");
            } else {
                assert_eq!(stamp, generation, "stamped after the reset began");
            }
        });
    }

    /// The quiesce: a drain resets while a live pair on another thread submits, polls and is
    /// freed. No submit, poll or free runs while the reset's call does, and a command stamped with the reset's
    /// new count is submitted only once its epoch is stored, so the reset's software aborts
    /// never reach it (the `spdk_reset_quiesce` spec's lasso, where `beginning` was cleared
    /// before the call).
    #[test]
    fn no_pair_submits_polls_or_frees_while_the_reset_call_runs() {
        loom::model(|| {
            let resets = Arc::new(Resets::default());
            let in_call = Arc::new(AtomicBool::new(false));
            let word = resets.register();
            let reset = {
                let (resets, in_call) = (Arc::clone(&resets), Arc::clone(&in_call));
                thread::spawn(move || {
                    let generation = resets.begin().unwrap();
                    // `spdk_nvme_ctrlr_reset`: CC.EN = 0, SPDK's aborts, RDY = 0 read.
                    in_call.store(true, Ordering::Relaxed);
                    in_call.store(false, Ordering::Relaxed);
                    resets.quiet(generation);
                })
            };
            // The pair's thread: a submit as `Core::stamp` makes it, then a poll as
            // `released` makes it.
            let (stamp, held) = resets.stamp(&word).unwrap();
            assert!(!in_call.load(Ordering::Relaxed), "a submit inside the reset's call");
            if stamp == 1 {
                assert_eq!(resets.read(), 1, "stamped the new count before its epoch");
            }
            drop(held);
            let held = resets.enter(&word).unwrap();
            assert!(!in_call.load(Ordering::Relaxed), "a poll inside the reset's call");
            drop(held);
            // The pair's free, as `quiesced` makes it, outside any poll.
            let held = resets.enter(&word).unwrap();
            assert!(!in_call.load(Ordering::Relaxed), "a free inside the reset's call");
            drop(held);
            reset.join().unwrap();
        });
    }

    /// The owner's rule: a handler of pair P (it runs inside P's poll, under P's word and its
    /// mark) may not touch pair Q of the same controller. While a reset begins, the handler's
    /// submit to and poll of Q are refused, not waited (the reset waits for P, held by this
    /// thread), and so is Q's free: nothing waits for ever.
    ///
    /// Weakened (the refusal taken out of `enter`), it fails both ways: where the reset has
    /// not begun the submit to Q is let through (the assertion), and where it has, the
    /// submit waits for a reset that waits for P, held by this thread: loom stops that
    /// livelock at its branch limit.
    #[test]
    fn a_handler_touching_another_pair_is_refused_and_nothing_waits_for_ever() {
        loom::model(|| {
            let resets = Arc::new(Resets::default());
            let (p, q) = (resets.register(), resets.register());
            let reset = {
                let resets = Arc::clone(&resets);
                thread::spawn(move || {
                    let generation = resets.begin().unwrap();
                    resets.quiet(generation);
                })
            };
            // P's poll, as `released` makes it, and its handler, as the trampoline marks it.
            let poll = resets.enter(&p).unwrap();
            let handler = resets.mark(Some(&p));
            assert!(resets.stamp(&q).is_err(), "a submit to Q is refused");
            assert!(resets.enter(&q).is_err(), "a poll of Q is refused");
            assert!(resets.refuses(Some(&q)), "Q's free is refused");
            assert!(resets.stamp(&p).is_ok(), "P's own submit goes on, under P's poll");
            drop(handler);
            drop(poll);
            reset.join().unwrap();
        });
    }

    /// Two drains reset at once: one begins, the other is refused while it runs (a reset is
    /// never nested); the epoch is the generation that ran.
    #[test]
    fn two_resets_at_once_never_nest() {
        loom::model(|| {
            let resets = Arc::new(Resets::default());
            let other = {
                let resets = Arc::clone(&resets);
                thread::spawn(move || {
                    let g = resets.begin();
                    if let Some(g) = g {
                        resets.quiet(g);
                    }
                    g
                })
            };
            let g = resets.begin();
            if let Some(g) = g {
                resets.quiet(g);
            }
            let theirs = other.join().unwrap();
            let ran = u64::from(g.is_some()) + u64::from(theirs.is_some());
            assert!(ran >= 1, "at least one reset ran");
            assert_eq!(resets.read(), ran, "each that ran counted its generation");
        });
    }
}
