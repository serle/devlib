//! The pair as a queue of completions: the driver's callback only marks a lease ended, and
//! the program takes each with `next`.

use core::ffi::c_void;

use devlib::Binds;
use devlib::errno::EDEADLK;
use devlib::lease::{self, Polled, SubmitError, Turns, Yields};
use worldports::{Booked, World};

use super::judge::{self, Core};
use super::{Completion, QueuePair};
use crate::abi;
use crate::catalogue::{
    Bound, spdk_nvme_ctrlr_process_admin_completions, spdk_nvme_ctrlr_reconnect_io_qpair,
    spdk_nvme_ns_cmd_flush, spdk_nvme_ns_cmd_read, spdk_nvme_ns_cmd_write,
    spdk_nvme_qpair_process_completions,
};
use crate::payload::{Blocks, IoBuffer};

/// The callback the driver is given for a polled pair: it queues, and runs no code of the
/// program's.
pub(super) unsafe extern "C" fn queued<T, const N: usize>(
    arg: *mut c_void,
    cpl: *const abi::spdk_nvme_cpl,
) {
    // SAFETY: the driver's completion is valid for the callback.
    let cpl = unsafe { *cpl };
    // SAFETY: `arg` is the context a submit of this table gave the driver, on the pair's
    // thread.
    let Some(completion) = (unsafe { judge::judged::<T, N>(arg, cpl) }) else {
        return;
    };
    // SAFETY: as above.
    unsafe { lease::queued::<T, Completion, N>(arg, completion) };
}

/// Runs `call` as a point where the pair's commands may end, then marks ended each held
/// abort a controller word now covers, all under the pair's hold: no reset of the controller
/// runs meanwhile.
///
/// Inside a handler of another pair of the controller it makes no call and answers
/// `-EDEADLK`: the owner's rule (cross-pair work goes back to the poll loop).
fn released<T, const N: usize>(core: &Core, call: impl FnOnce() -> i32) -> i32 {
    let Ok(held) = core.hold() else {
        return -EDEADLK.get();
    };
    let answer = unheld::<T, N, i32>(core, call);
    drop(held);
    answer
}

/// As [`released`], without the pair's hold: for [`QueuePair::during`], whose call is a reset
/// of the controller, which would wait for the hold.
fn unheld<T, const N: usize, R>(core: &Core, call: impl FnOnce() -> R) -> R {
    let answer = call();
    core.release::<T, N>(|context, completion| {
        // SAFETY: the context is a lease of this pair's table still out, on its thread.
        unsafe { lease::queued::<T, Completion, N>(context, completion) }
    });
    answer
}

impl<W: World, T, const N: usize> QueuePair<W, T, Polled, N> {
    /// Reads `at.count` blocks at `at.lba` into `lent`, which is the device's until
    /// [`next`](Self::next) hands it back. A slot stays taken until then, so a program that
    /// does not take its completions is answered `Full` here.
    ///
    /// # Errors
    ///
    /// As the inline pair's `read`.
    ///
    /// # Safety
    ///
    /// As the inline pair's `read`.
    #[track_caller]
    pub unsafe fn read<L>(
        &mut self,
        lib: &Bound<W, L>,
        at: Blocks,
        mut lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_nvme_ns_cmd_read>,
        T: IoBuffer,
    {
        let (q, to) = (self.raw.as_ptr(), lent.as_mut_ptr());
        let core = &**self.core;
        self.door.turn(|door| {
            // No hold of another pair of the controller inside a handler: the owner's rule.
            let Ok((stamp, held)) = core.hold_submit() else {
                return Err(SubmitError::InHandler(lent));
            };
            let lease = door.lend_booked(lent)?;
            let (cb, arg) = (queued::<T, N>, door.context(&lease));
            core.stamp(&lease, stamp);
            // SAFETY: the pair is live and the callback is this table's; the rest by this
            // function's contract.
            let code = unsafe {
                lib.spdk_nvme_ns_cmd_read(at.ns, q, to, at.lba, at.count, cb, arg, at.flags)
            };
            drop(held);
            door.settle_booked(lease, code)
        })
    }

    /// Writes `at.count` blocks at `at.lba` from `lent`. As [`read`](Self::read).
    ///
    /// # Errors
    ///
    /// As [`read`](Self::read)'s.
    ///
    /// # Safety
    ///
    /// As [`read`](Self::read)'s.
    #[track_caller]
    pub unsafe fn write<L>(
        &mut self,
        lib: &Bound<W, L>,
        at: Blocks,
        mut lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_nvme_ns_cmd_write>,
        T: IoBuffer,
    {
        let (q, from) = (self.raw.as_ptr(), lent.as_mut_ptr());
        let core = &**self.core;
        self.door.turn(|door| {
            // No hold of another pair of the controller inside a handler: the owner's rule.
            let Ok((stamp, held)) = core.hold_submit() else {
                return Err(SubmitError::InHandler(lent));
            };
            let lease = door.lend_booked(lent)?;
            let (cb, arg) = (queued::<T, N>, door.context(&lease));
            core.stamp(&lease, stamp);
            // SAFETY: as `read`'s.
            let code = unsafe {
                lib.spdk_nvme_ns_cmd_write(at.ns, q, from, at.lba, at.count, cb, arg, at.flags)
            };
            drop(held);
            door.settle_booked(lease, code)
        })
    }

    /// Asks the namespace to make what it has taken durable; `lent` comes back from
    /// [`next`](Self::next) with the completion.
    ///
    /// # Errors
    ///
    /// As [`read`](Self::read)'s.
    ///
    /// # Safety
    ///
    /// As the inline pair's `flush`.
    #[track_caller]
    pub unsafe fn flush<L>(
        &mut self,
        lib: &Bound<W, L>,
        ns: *mut abi::spdk_nvme_ns,
        lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_nvme_ns_cmd_flush>,
        T: Booked,
    {
        let q = self.raw.as_ptr();
        let core = &**self.core;
        self.door.turn(|door| {
            // No hold of another pair of the controller inside a handler: the owner's rule.
            let Ok((stamp, held)) = core.hold_submit() else {
                return Err(SubmitError::InHandler(lent));
            };
            let lease = door.lend_booked(lent)?;
            let (cb, arg) = (queued::<T, N>, door.context(&lease));
            core.stamp(&lease, stamp);
            // SAFETY: as `read`'s.
            let code = unsafe { lib.spdk_nvme_ns_cmd_flush(ns, q, cb, arg) };
            drop(held);
            door.settle_booked(lease, code)
        })
    }

    /// Polls the device: the completions it finds are kept for [`next`](Self::next), and no
    /// code of the program's runs. It answers how many, or a negated errno.
    ///
    /// # Safety
    ///
    /// As the inline pair's `poll`.
    #[track_caller]
    pub unsafe fn poll<L>(&mut self, lib: &Bound<W, L>, most: u32) -> i32
    where
        L: Binds<spdk_nvme_qpair_process_completions>,
    {
        let (q, core) = (self.raw.as_ptr(), &**self.core);
        self.door.turn(|_| {
            released::<T, N>(core, || {
                // SAFETY: the pair is live, and by this function's contract the thread is
                // right.
                unsafe { lib.spdk_nvme_qpair_process_completions(q, most) }
            })
        })
    }

    /// Polls the admin queue, and then the pair unless the admin poll failed. As the inline
    /// pair's `poll_after_admin`.
    ///
    /// # Safety
    ///
    /// As the inline pair's `poll_after_admin`.
    #[track_caller]
    pub unsafe fn poll_after_admin<L>(&mut self, lib: &Bound<W, L>, most: u32) -> i32
    where
        L: Binds<spdk_nvme_ctrlr_process_admin_completions>
            + Binds<spdk_nvme_qpair_process_completions>,
    {
        let (q, c, core) = (self.raw.as_ptr(), self.controller.as_ptr(), &**self.core);
        let controller = &self.controller;
        self.door.turn(|_| {
            released::<T, N>(core, || {
                // The admin queue, after the pair's hold: no reset runs while it is held.
                let queue = controller.admin();
                // SAFETY: the controller is attached, since the pair holds a count of it.
                let admin = unsafe { lib.spdk_nvme_ctrlr_process_admin_completions(c) };
                drop(queue);
                if admin < 0 {
                    return admin;
                }
                // SAFETY: as `poll`'s.
                unsafe { lib.spdk_nvme_qpair_process_completions(q, most) }
            })
        })
    }

    /// Connects the pair again after a controller reset. As the inline pair's `reconnect`.
    ///
    /// # Safety
    ///
    /// As the inline pair's `reconnect`.
    #[track_caller]
    pub unsafe fn reconnect<L>(&mut self, lib: &Bound<W, L>) -> i32
    where
        L: Binds<spdk_nvme_ctrlr_reconnect_io_qpair>,
    {
        let (q, core, controller) = (self.raw.as_ptr(), &**self.core, &self.controller);
        self.door.turn(|_| {
            released::<T, N>(core, || {
                // On the PCI bus the connect sends Create CQ and Create SQ: the admin queue,
                // after the pair's hold.
                let _queue = controller.admin();
                // SAFETY: the pair is live and the thread is right, by the contract.
                unsafe { lib.spdk_nvme_ctrlr_reconnect_io_qpair(q) }
            })
        })
    }

    /// Runs `call` as a point where the pair's commands may end: for a call on the pair's
    /// controller that ends them (`spdk_nvme_ctrlr_reset`). They are kept for `next`. As
    /// the inline pair's `during`: the call disconnects every pair of the controller, so
    /// with several pairs nest one `during` inside another.
    pub fn during<R>(&mut self, call: impl FnOnce() -> R) -> R {
        let core = &**self.core;
        self.door.turn(|_| unheld::<T, N, _>(core, call))
    }

    /// The oldest completion not yet taken: what was lent, and how its command ended.
    #[inline]
    #[expect(
        clippy::should_implement_trait,
        reason = "polled between takes: no iterator"
    )]
    pub fn next(&mut self) -> Option<(T, Completion)> {
        self.door.next()
    }
}

impl<W: World, L, T, const N: usize> Yields<Bound<W, L>> for QueuePair<W, T, Polled, N>
where
    L: Binds<spdk_nvme_qpair_process_completions>,
{
    unsafe fn poll(&mut self, lib: &Bound<W, L>) -> i32 {
        // SAFETY: by this function's contract, which is the pair's `poll`'s.
        unsafe { QueuePair::<W, T, Polled, N>::poll(self, lib, 0) }
    }
    fn next(&mut self) -> Option<(T, Completion)> {
        QueuePair::<W, T, Polled, N>::next(self)
    }
}

impl<W: World, L, T, K, const N: usize> Turns<Bound<W, L>, K> for QueuePair<W, T, Polled, N>
where
    L: Binds<spdk_nvme_qpair_process_completions>,
    K: FnMut(T, Completion),
{
    unsafe fn turn(&mut self, lib: &Bound<W, L>, sink: &mut K) -> i32 {
        // SAFETY: by this function's contract, which is the pair's `poll`'s.
        let n = unsafe { QueuePair::<W, T, Polled, N>::poll(self, lib, 0) };
        while let Some((lent, status)) = QueuePair::<W, T, Polled, N>::next(self) {
            sink(lent, status);
        }
        n
    }
}
