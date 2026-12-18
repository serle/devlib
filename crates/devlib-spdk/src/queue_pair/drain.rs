//! The pair's drain: the end that hands every part back at the controller's own word (the
//! `spdk_reset` spec, model-checked), where a free alone hands back only SPDK's.
//!
//! On the PCI bus, in this order:
//!
//! 1. reap what the controller already wrote;
//! 2. a Delete SQ of the pair's queue, sent raw and its completion read;
//! 3. acknowledged: reap again (the controller wrote each command's end, or its abort, before
//!    acknowledging), a Delete CQ sent raw and its completion read, then the free. SPDK's own
//!    Delete SQ inside the free then fails, and it skips its Delete CQ, which is why this one
//!    is sent here: the queue identifier is then reusable;
//! 4. not acknowledged (refused, no answer by the deadline, the admin queue failed): a reset
//!    of the controller first, whose `CSTS.RDY = 0` read stores the epoch, and every abort of
//!    a command submitted before it ends its part [`Ended::Reset`]; then the free. The pair's
//!    rings are never freed while the controller may still write them: where the reset fails,
//!    the pair is not freed at all, and what it holds is kept for good (counted `leaked`).
//!
//! Over a fabric, the pair is a connection: its free tears it down (the RDMA queue pair is
//! destroyed, a TCP connection closed), after which the far end reaches none of this host's
//! memory; that free is the word, and its aborts end their parts [`Ended::DestroyAcked`].
//!
//! [`Ended::Reset`]: devlib::lease::Ended::Reset
//! [`Ended::DestroyAcked`]: devlib::lease::Ended::DestroyAcked

use core::cell::Cell;
use core::ffi::c_void;
use core::mem::{self, ManuallyDrop};
use core::ptr;
use std::time::Duration;

use devlib::Binds;
use devlib::lease::{self, Inline, Ledger, Polled};
use worldports::{Clock, Timestamp, World};

use super::inline::Completed;
use super::judge::{Core, CoreBox};
use super::{Completion, QueuePair, Within};
use crate::abi;
use crate::catalogue::{
    Bound, spdk_nvme_ctrlr_cmd_admin_raw, spdk_nvme_ctrlr_process_admin_completions,
    spdk_nvme_ctrlr_reset, spdk_nvme_qpair_get_id, spdk_nvme_qpair_process_completions,
};
use crate::controller::Controller;

/// NVMe admin opcode: Delete I/O Submission Queue.
const DELETE_SQ: u16 = 0x00;
/// NVMe admin opcode: Delete I/O Completion Queue.
const DELETE_CQ: u16 = 0x04;

/// How the controller answered an admin command of the drain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answered {
    /// It completed the command with success.
    Done,
    /// It completed the command with this status (the completion's status word).
    Failed(u16),
    /// No completion by the deadline, or the admin queue failed: the command's buffer-less
    /// context is kept for good.
    Unanswered,
    /// The driver refused to send it (a negated errno).
    Refused(i32),
}

/// What a drain did, and what became of every lease.
#[derive(Clone, Copy, Debug)]
pub struct Drained {
    /// The final ledger.
    pub ledger: Ledger,
    /// The pair's queue identifier.
    pub qid: u16,
    /// The Delete SQ's answer; `None` over a fabric, or in a forked child.
    pub delete_sq: Option<Answered>,
    /// The Delete CQ's answer; `None` where the Delete SQ was not acknowledged.
    pub delete_cq: Option<Answered>,
    /// The reset made where the Delete SQ was not acknowledged, before the free: its
    /// generation, or the negated errno of its failure. After a failure the pair is not
    /// freed (its rings stay, for the controller may still write them), every lease still out
    /// is kept for good (`leaked`), and the drain's count of the controller is kept too, so
    /// that controller is never detached: a detach would free the pair and run its commands'
    /// callbacks.
    pub reset: Option<Result<u64, i32>>,
    /// Leases no controller word ended: their values were not dropped (the device may still
    /// reach them), and are kept for good.
    pub leaked: u32,
    /// Refused before any call: the drain was made inside a handler of another pair of the
    /// controller, a callback under its admin queue, or inside its reset (the owner's rule:
    /// cross-pair work goes back to the poll loop). The pair is kept for good, as after a
    /// failed reset: every lease still out is `leaked`, and the controller is never detached.
    pub refused: bool,
}

/// The rows a drain calls.
pub trait DrainRows:
    Binds<spdk_nvme_ctrlr_cmd_admin_raw>
    + Binds<spdk_nvme_ctrlr_process_admin_completions>
    + Binds<spdk_nvme_ctrlr_reset>
    + Binds<spdk_nvme_qpair_get_id>
    + Binds<spdk_nvme_qpair_process_completions>
{
}

impl<L> DrainRows for L where
    L: Binds<spdk_nvme_ctrlr_cmd_admin_raw>
        + Binds<spdk_nvme_ctrlr_process_admin_completions>
        + Binds<spdk_nvme_ctrlr_reset>
        + Binds<spdk_nvme_qpair_get_id>
        + Binds<spdk_nvme_qpair_process_completions>
{
}

/// The callback of a drain's admin command: it writes the completion where `arg` points.
unsafe extern "C" fn answered(arg: *mut c_void, cpl: *const abi::spdk_nvme_cpl) {
    // SAFETY: the completion is valid for the callback.
    let cpl = unsafe { *cpl };
    // SAFETY: `arg` is the `Cell` the drain boxed for this command, kept until this has run.
    let slot = unsafe { &*arg.cast::<Cell<Option<abi::spdk_nvme_cpl>>>() };
    slot.set(Some(cpl));
}

/// Sends `opc` naming queue `qid` and polls the admin queue until it is answered or
/// `deadline` passes.
///
/// # Safety
///
/// The controller is attached and the queue is the drain's own pair's.
unsafe fn admin<W: World, L: DrainRows>(
    lib: &Bound<W, L>,
    controller: &Controller<W>,
    opc: u16,
    qid: u16,
    deadline: Timestamp,
) -> Answered {
    let mut cmd = abi::spdk_nvme_cmd {
        opc_bits: opc,
        cdw10: u32::from(qid),
        ..abi::spdk_nvme_cmd::default()
    };
    let ctrlr = controller.as_ptr();
    // The admin queue, held from the send until the answer or the deadline: no reset runs
    // meanwhile, and no other thread's admin use.
    let _queue = controller.admin();
    let slot = Box::into_raw(Box::new(Cell::new(None::<abi::spdk_nvme_cpl>)));
    // SAFETY: the controller is attached; the command carries no data; `slot` is kept until
    // the callback has run (below, or for good).
    let code = unsafe {
        lib.spdk_nvme_ctrlr_cmd_admin_raw(
            ctrlr,
            &raw mut cmd,
            ptr::null_mut(),
            0,
            answered,
            slot.cast(),
        )
    };
    if code != 0 {
        // SAFETY: refused: the callback never runs, so the box is this function's again.
        drop(unsafe { Box::from_raw(slot) });
        return Answered::Refused(code);
    }
    loop {
        // SAFETY: the controller is attached; the callbacks of the program's own admin
        // commands are the drain's contract.
        let polled = unsafe { lib.spdk_nvme_ctrlr_process_admin_completions(ctrlr) };
        // SAFETY: the box is live: it is freed below only once the callback has run.
        if let Some(cpl) = unsafe { (*slot).get() } {
            // SAFETY: the callback has run, once: the box is this function's again.
            drop(unsafe { Box::from_raw(slot) });
            return if cpl.status_raw >> 1 == 0 {
                Answered::Done
            } else {
                Answered::Failed(cpl.status_raw)
            };
        }
        if polled < 0 || lib.world().clock().now() >= deadline {
            // The callback may still run: the box is kept for it, for good.
            return Answered::Unanswered;
        }
    }
}

/// What the drain's steps did.
#[derive(Default)]
struct Done {
    qid: u16,
    delete_sq: Option<Answered>,
    delete_cq: Option<Answered>,
    reset: Option<Result<u64, i32>>,
    refused: bool,
}

impl Done {
    /// Whether the pair was left unfreed: the drain was refused, or its reset failed.
    fn kept(&self) -> bool {
        self.refused || matches!(self.reset, Some(Err(_)))
    }
}

/// The steps of the drain, run inside a dispatch point of the pair. `free` frees the pair;
/// `release` hands back each held abort a controller word now covers.
///
/// # Safety
///
/// As [`QueuePair::drain`]'s.
unsafe fn steps<W: World, L: DrainRows>(
    lib: &Bound<W, L>,
    controller: &Controller<W>,
    core: &Core,
    deadline: Duration,
    free: impl FnOnce(),
    release: impl Fn(),
) -> Done {
    if core.refused_here() {
        return Done {
            refused: true,
            ..Done::default()
        };
    }
    let q = core.qpair.as_ptr();
    let free = || super::quiesced(controller, core, free);
    // SAFETY: the pair is live until `free`.
    let qid = unsafe { lib.spdk_nvme_qpair_get_id(q) };
    if !controller.is_pcie() {
        free();
        release();
        return Done {
            qid,
            ..Done::default()
        };
    }
    // On the world's clock, so a simulated drain reaches its unanswered path when told.
    let deadline = lib.world().clock().now() + deadline;
    let held = core.hold().ok();
    // SAFETY: the pair is live; this is its thread, by the contract.
    let _ = unsafe { lib.spdk_nvme_qpair_process_completions(q, 0) };
    drop(held);
    // SAFETY: the controller is attached (the pair holds a count); the queue is the pair's.
    let sq = unsafe { admin(lib, controller, DELETE_SQ, qid, deadline) };
    if sq == Answered::Done {
        core.acked.set(true);
        let held = core.hold().ok();
        // SAFETY: as above: the completion queue is still there, and holds what the
        // controller wrote of every command before it acknowledged.
        let _ = unsafe { lib.spdk_nvme_qpair_process_completions(q, 0) };
        drop(held);
        release();
        // SAFETY: as above.
        let cq = unsafe { admin(lib, controller, DELETE_CQ, qid, deadline) };
        free();
        release();
        return Done {
            qid,
            delete_sq: Some(sq),
            delete_cq: Some(cq),
            reset: None,
            refused: false,
        };
    }
    // Not acknowledged: the controller may still write this pair's completion queue, so its
    // rings are not freed until a reset has read it quiet (CSTS.RDY = 0, the epoch stored).
    // SAFETY: by the drain's contract: no other thread uses the controller or a pair of it.
    let reset = unsafe { controller.reset(lib) }.map_err(|e| e.raw_os_error().map_or(-1, |n| -n));
    release();
    if reset.is_ok() {
        free();
        release();
    }
    // A failed reset read nothing quiet: the pair is never freed, and what it still holds
    // is kept for good, counted leaked.
    Done {
        qid,
        delete_sq: Some(sq),
        delete_cq: None,
        reset: Some(reset),
        refused: false,
    }
}

/// After the drain: where the pair was not freed (its reset failed), SPDK still holds it on
/// the controller with a tracker per command out, each calling into the core through the
/// door's storage, and a detach would free it and run those callbacks. So the core and the
/// drain's count of the controller are kept for good: that controller is never detached.
///
/// Both are held in `ManuallyDrop` from the moment they are moved out of the pair, so that an
/// unwind through the drain (a handler's panic, resumed after the free) leaks them too.
fn keep_or_drop<W: World>(
    kept: bool,
    core: ManuallyDrop<CoreBox>,
    controller: ManuallyDrop<Controller<W>>,
) {
    if !kept {
        drop(ManuallyDrop::into_inner(core));
        drop(ManuallyDrop::into_inner(controller));
    }
}

/// The end of a lease the drain left: an answered one is dropped; one no word ended is kept
/// for good, and counted.
pub(super) fn rest<T, S>(leaked: &Cell<u32>) -> impl FnMut(T, Option<S>) + '_ {
    move |lent, status| match status {
        Some(_) => drop(lent),
        None => {
            leaked.set(leaked.get() + 1);
            mem::forget(lent);
        }
    }
}

/// As [`rest`], for an end that counts nothing: a free with no drain, whose aborts no
/// controller word covers.
pub(super) fn kept<T, S>(lent: T, status: Option<S>) {
    match status {
        Some(_) => drop(lent),
        None => mem::forget(lent),
    }
}

impl<W: World, T, H, const N: usize> QueuePair<W, T, Inline<H>, N>
where
    H: FnMut(T, Completion, &mut Within<'_, W, T, N>),
{
    /// Ends the pair at the controller's word, handing the handler every command still out.
    /// It answers what was done, and the ledger. In a forked child no call is made, and what
    /// was lent is kept for good.
    ///
    /// On the PCI bus: what the controller already wrote is reaped; a Delete SQ of the pair's
    /// queue is sent raw. Acknowledged, the completions are reaped again, a Delete CQ is sent
    /// raw (so the queue identifier is reusable), and the pair is freed. Not acknowledged, the
    /// controller is reset first (its `CSTS.RDY = 0` read ends every command submitted before
    /// it [`Ended::Reset`](devlib::lease::Ended::Reset)), and only then is the pair freed; a
    /// failed reset leaves it unfreed. Over a fabric the free, which tears the connection
    /// down, is the word.
    ///
    /// # Panics
    ///
    /// With the handler's own panic, after the pair is freed.
    ///
    /// # Safety
    ///
    /// `lib` is of the pair's world and this thread is the pair's. On the PCI bus, whatever the
    /// controller answers (the drain may reset it, as [`Controller::reset`] does, whose
    /// contract this is): the controller's other pairs, and other drains, may run on other
    /// threads, since the drain's admin commands hold the admin queue and its reset holds
    /// every pair and the admin queue (they wait, they do not race); no other thread uses the
    /// controller or a pair through the raw rows during the drain, nothing else resets it
    /// meanwhile, and the callbacks of the program's own admin commands are sound to run on
    /// this thread. Two drains needing a reset at once each make their own, one after the
    /// other: the second waits for the first to end. Inside a handler of another pair of the
    /// controller, a callback under its admin queue, or one of its resets, the drain is
    /// refused before any call (`refused`) and the pair is kept, as for a failed reset (the
    /// owner's rule: cross-pair work goes back to the poll loop). No other pair's door need be
    /// open: on the PCI bus a reset runs no pair's callback inside the call.
    #[track_caller]
    pub unsafe fn drain<L: DrainRows>(
        self,
        lib: &Bound<W, L>,
        deadline: Duration,
        handler: &mut H,
    ) -> Drained {
        let mut this = ManuallyDrop::new(self);
        let (raw, ours) = (this.raw.as_ptr(), this.is_ours());
        // SAFETY: `this` is never used or dropped again, so each field is moved out once;
        // the core and the count are dropped after the door, below.
        let free = unsafe { ptr::read(&raw const this.free) };
        // SAFETY: as above. Both are released only on a normal return where the pair was
        // freed: an unwind leaks them, as a kept pair needs (SPDK may still reach the core).
        let controller = unsafe { ptr::read(&raw const this.controller) };
        // SAFETY: as above.
        let core = unsafe { ptr::read(&raw const this.core) };
        let (leaked, mut done) = (Cell::new(0), Done::default());
        let ledger = this.door.close::<Completed<W, H>>(
            handler,
            |door| {
                if !ours {
                    return;
                }
                let release = || {
                    let _handler = core.mark_handler();
                    core.release::<T, N>(|context, completion| {
                        // SAFETY: a lease of this pair's table still out, on its thread,
                        // inside its dispatch point, which was entered with an `H`.
                        unsafe {
                            lease::arrived::<Completed<W, H>, T, Completion, N>(
                                context, completion,
                            );
                        }
                    });
                };
                let free = || {
                    // SAFETY: the pair is live and is not used again; the handler is set for
                    // the callbacks the free runs. It answers 0.
                    let _ = unsafe { free.always().spdk_nvme_ctrlr_free_io_qpair(raw) };
                };
                // SAFETY: by this function's contract.
                done = unsafe { steps(lib, &controller, &core, deadline, free, release) };
                if done.kept() {
                    door.keep();
                }
            },
            rest(&leaked),
        );
        if done.kept() {
            leaked.set(ledger.out);
        }
        // SAFETY: as above: the door, with the custody table it owns, is dropped once (its
        // storage kept for good where the pair was not freed).
        drop(unsafe { ptr::read(&raw const this.door) });
        keep_or_drop(done.kept(), core, controller);
        Drained {
            ledger,
            qid: done.qid,
            delete_sq: done.delete_sq,
            delete_cq: done.delete_cq,
            reset: done.reset,
            leaked: leaked.get(),
            refused: done.refused,
        }
    }
}

impl<W: World, T, const N: usize> QueuePair<W, T, Polled, N> {
    /// Ends the pair at the controller's word, giving `sink` every completion not yet taken
    /// and every command still out: as the inline pair's [`drain`](QueuePair::drain).
    ///
    /// # Safety
    ///
    /// As the inline pair's `drain`.
    #[track_caller]
    pub unsafe fn drain<L: DrainRows>(
        self,
        lib: &Bound<W, L>,
        deadline: Duration,
        mut sink: impl FnMut(T, Completion),
    ) -> Drained {
        let mut this = ManuallyDrop::new(self);
        let (raw, ours) = (this.raw.as_ptr(), this.is_ours());
        // SAFETY: as the inline pair's.
        let free = unsafe { ptr::read(&raw const this.free) };
        // SAFETY: as above. Both are released only on a normal return where the pair was
        // freed: an unwind leaks them, as a kept pair needs (SPDK may still reach the core).
        let controller = unsafe { ptr::read(&raw const this.controller) };
        // SAFETY: as above.
        let core = unsafe { ptr::read(&raw const this.core) };
        let mut done = Done::default();
        if ours {
            this.door.turn(|_| {
                let release = || {
                    core.release::<T, N>(|context, completion| {
                        // SAFETY: a lease of this pair's table still out, on its thread.
                        unsafe { lease::queued::<T, Completion, N>(context, completion) }
                    });
                };
                let free = || {
                    // SAFETY: as the inline pair's.
                    let _ = unsafe { free.always().spdk_nvme_ctrlr_free_io_qpair(raw) };
                };
                // SAFETY: by this function's contract.
                done = unsafe { steps(lib, &controller, &core, deadline, free, release) };
            });
        }
        // Kept before the sink runs: a panic of the sink then leaves the table held.
        if done.kept() {
            this.door.keep();
        }
        while let Some((lent, completion)) = this.door.next() {
            sink(lent, completion);
        }
        let leaked = Cell::new(0);
        this.door.end(|| (), rest(&leaked));
        let ledger = this.door.ledger();
        if done.kept() {
            leaked.set(ledger.out);
        }
        // SAFETY: as above: the door is dropped once (its storage kept for good where the
        // pair was not freed), and then the core.
        drop(unsafe { ptr::read(&raw const this.door) });
        keep_or_drop(done.kept(), core, controller);
        Drained {
            ledger,
            qid: done.qid,
            delete_sq: done.delete_sq,
            delete_cq: done.delete_cq,
            reset: done.reset,
            leaked: leaked.get(),
            refused: done.refused,
        }
    }
}

#[cfg(test)]
mod tests {
    use core::cell::Cell;
    use core::ffi::c_void;

    use super::answered;
    use crate::abi;

    #[test]
    fn an_admin_answer_is_written_where_the_drain_boxed_its_cell() {
        let cell = Box::new(Cell::new(None::<abi::spdk_nvme_cpl>));
        let arg = Box::into_raw(cell);
        let cpl = abi::spdk_nvme_cpl {
            status_raw: 1,
            ..Default::default()
        };
        // SAFETY: `arg` is a live boxed cell, `cpl` a completion valid for the call.
        unsafe { answered(arg.cast::<c_void>(), &raw const cpl) };
        // SAFETY: the allocation `into_raw` gave, freed once.
        let cell = unsafe { Box::from_raw(arg) };
        assert_eq!(cell.get().map(|c| c.status_raw), Some(1));
    }
}
