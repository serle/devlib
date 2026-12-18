//! The pair in the driver's own shape: a handler, run inside the driver's callback.

use core::ffi::c_void;
use core::fmt;
use core::marker::PhantomData;
use core::mem::ManuallyDrop;
use core::ptr;

use devlib::Binds;
use devlib::errno::EDEADLK;
use devlib::lease::{
    self, Delivers, Dispatches, Inline, Inside, Leases, Ledger, SubmitError, Turns,
};
use worldports::{Booked, World};

use super::judge::{self, Core};
use super::{Completion, QueuePair, QueuePairSpec};
use crate::abi;
use crate::catalogue::{
    Bound, spdk_nvme_ctrlr_alloc_io_qpair, spdk_nvme_ctrlr_free_io_qpair,
    spdk_nvme_ctrlr_process_admin_completions, spdk_nvme_ctrlr_reconnect_io_qpair,
    spdk_nvme_ns_cmd_flush, spdk_nvme_ns_cmd_read, spdk_nvme_ns_cmd_write,
    spdk_nvme_qpair_process_completions,
};
use crate::error::CreateError;
use crate::payload::{Blocks, IoBuffer};

/// What a handler is given beside its completion: calls the driver allows inside a callback
/// of the pair, and nothing else. The pair itself is out of its reach.
///
/// It offers `read` and `write`. The driver also allows a flush there (the catalogue's
/// `inside:` is the driver's whole list); a handler that needs one makes it at the pair's
/// next submit.
///
/// A completion that a submit made here causes (after a reset, the commands that were out)
/// is delivered after the running handler returns, never inside it.
pub struct Within<'a, W: World, T, const N: usize> {
    inside: Inside<'a, T, N, Completion>,
    cb: abi::spdk_nvme_cmd_cb,
    world: PhantomData<fn(W)>,
}

impl<W: World, T, const N: usize> Within<'_, W, T, N> {
    /// The pair's core, which the door's handle is.
    fn core(&self) -> &Core {
        // SAFETY: the handle is the pair's boxed core, set at its making, and the pair is
        // live while a dispatch point of it runs.
        unsafe { &*self.inside.handle().cast::<Core>() }
    }

    /// Submits a read from inside a handler, lending `lent` until its completion.
    ///
    /// # Errors
    ///
    /// As [`QueuePair::read`]'s.
    ///
    /// # Safety
    ///
    /// As [`QueuePair::read`]'s.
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
        let to = lent.as_mut_ptr();
        // No hold of another pair of the controller inside a handler: the owner's rule.
        let Ok((stamp, held)) = self.core().hold_submit() else {
            return Err(SubmitError::InHandler(lent));
        };
        let lease = self.inside.lend_booked(lent)?;
        let (q, arg) = (self.core().qpair.as_ptr(), self.inside.context(&lease));
        self.core().stamp(&lease, stamp);
        // SAFETY: the pair is live, since a dispatch point of its owner is running; `cb` is
        // the owner's trampoline for this table; the rest by this function's contract.
        let code = unsafe {
            lib.spdk_nvme_ns_cmd_read(at.ns, q, to, at.lba, at.count, self.cb, arg, at.flags)
        };
        drop(held);
        self.inside.settle_booked(lease, code)
    }

    /// Submits a write from inside a handler, lending `lent` until its completion.
    ///
    /// # Errors
    ///
    /// As [`QueuePair::write`]'s.
    ///
    /// # Safety
    ///
    /// As [`QueuePair::write`]'s.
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
        let from = lent.as_mut_ptr();
        // No hold of another pair of the controller inside a handler: the owner's rule.
        let Ok((stamp, held)) = self.core().hold_submit() else {
            return Err(SubmitError::InHandler(lent));
        };
        let lease = self.inside.lend_booked(lent)?;
        let (q, arg) = (self.core().qpair.as_ptr(), self.inside.context(&lease));
        self.core().stamp(&lease, stamp);
        // SAFETY: as `read`'s.
        let code = unsafe {
            lib.spdk_nvme_ns_cmd_write(at.ns, q, from, at.lba, at.count, self.cb, arg, at.flags)
        };
        drop(held);
        self.inside.settle_booked(lease, code)
    }

    /// How many leases are with the device.
    #[must_use]
    pub fn outstanding(&self) -> u32 {
        self.inside.outstanding()
    }
}

impl<W: World, T, const N: usize> fmt::Debug for Within<'_, W, T, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Within")
            .field("outstanding", &self.inside.outstanding())
            .finish_non_exhaustive()
    }
}

/// Names the handler of an inline pair.
pub(super) struct Completed<W, H>(PhantomData<fn(W, H)>);

impl<W: World, T, H, const N: usize> Delivers<T, Completion, N> for Completed<W, H>
where
    H: FnMut(T, Completion, &mut Within<'_, W, T, N>),
{
    type Handler = H;
    fn deliver(
        handler: &mut H,
        lent: T,
        status: Completion,
        inside: &Inside<'_, T, N, Completion>,
    ) {
        let mut within = Within {
            inside: *inside,
            cb: arrived::<W, T, H, N>,
            world: PhantomData,
        };
        handler(lent, status, &mut within);
    }
}

/// The callback the driver is given for an inline pair.
pub(super) unsafe extern "C" fn arrived<W: World, T, H, const N: usize>(
    arg: *mut c_void,
    cpl: *const abi::spdk_nvme_cpl,
) where
    H: FnMut(T, Completion, &mut Within<'_, W, T, N>),
{
    // SAFETY: the driver's completion is valid for the callback.
    let cpl = unsafe { *cpl };
    // SAFETY: `arg` is the context a submit of this table gave the driver, on the pair's
    // thread.
    let Some(completion) = (unsafe { judge::judged::<T, N>(arg, cpl) }) else {
        return;
    };
    // SAFETY: as above.
    let handle = unsafe { lease::handle_of::<T, Completion, N>(arg) };
    // SAFETY: the handle is the pair's core, live while the pair is.
    let core = unsafe { &*handle.cast::<Core>() };
    // The handler runs under its mark: it may not touch another pair of the controller.
    let _handler = core.mark_handler();
    // SAFETY: as above, and every dispatch point of the pair is entered with an `H`.
    unsafe { lease::arrived::<Completed<W, H>, T, Completion, N>(arg, completion) };
}

/// Runs `call` inside a dispatch point of the pair, then hands its handler each held abort a
/// controller word now covers (a reset whose `RDY = 0` was read since it was held), all under
/// the pair's hold: no reset of the controller runs meanwhile, and a handler's submit inside
/// is held by it.
///
/// Inside a handler of another pair of the controller it makes no call and answers
/// `-EDEADLK`: the owner's rule (cross-pair work goes back to the poll loop).
fn released<W: World, T, H, const N: usize>(core: &Core, call: impl FnOnce() -> i32) -> i32
where
    H: FnMut(T, Completion, &mut Within<'_, W, T, N>),
{
    let Ok(held) = core.hold() else {
        return -EDEADLK.get();
    };
    let answer = unheld::<W, T, H, N, i32>(core, call);
    drop(held);
    answer
}

/// As [`released`], without the pair's hold: for [`QueuePair::during`], whose call is a reset
/// of the controller, which would wait for the hold.
fn unheld<W: World, T, H, const N: usize, R>(core: &Core, call: impl FnOnce() -> R) -> R
where
    H: FnMut(T, Completion, &mut Within<'_, W, T, N>),
{
    let answer = call();
    let _handler = core.mark_handler();
    core.release::<T, N>(|context, completion| {
        // SAFETY: the context is a lease of this pair's table still out, this is the pair's
        // thread, and the running dispatch point was entered with an `H`.
        unsafe { lease::arrived::<Completed<W, H>, T, Completion, N>(context, completion) }
    });
    answer
}

impl<W: World, T, H, const N: usize> QueuePair<W, T, Inline<H>, N>
where
    H: FnMut(T, Completion, &mut Within<'_, W, T, N>),
{
    /// Makes the pair `spec` declares, in the driver's own shape: its completions are calls
    /// of a handler. What it lends it keeps in `store`, which it borrows for as long as it
    /// lives. Over fabrics the pair is a connection of its own, made on the calling thread,
    /// which waits for it.
    ///
    /// # Errors
    ///
    /// The library's failure, which has no reason ([`CreateError`]): the controller has no
    /// queue left, or the connection could not be made. The spec comes back in the error.
    ///
    /// # Safety
    ///
    /// `lib` is of the world the controller was attached in. The options, where given, came
    /// from `spdk_nvme_ctrlr_get_default_io_qpair_opts` with this structure's size. This
    /// thread alone uses the pair. No call made with the pair's raw pointer frees it, and
    /// none polls or reconnects it while a lease is out.
    #[track_caller]
    pub unsafe fn new<'c, 'a, L>(
        lib: &Bound<W, L>,
        spec: QueuePairSpec<'c, 'a, W>,
        store: Leases<T, N, Completion>,
    ) -> Result<Self, CreateError<QueuePairSpec<'c, 'a, W>>>
    where
        L: Binds<spdk_nvme_ctrlr_alloc_io_qpair> + Binds<spdk_nvme_ctrlr_free_io_qpair>,
    {
        // SAFETY: by this function's contract.
        unsafe { Self::alloc(lib, spec, store) }
    }

    /// Reads `at.count` blocks at `at.lba` into `lent`, which is the device's until the
    /// handler is given it back with the command's completion.
    ///
    /// It is a dispatch point: after a reset or a transport failure the driver ends the
    /// commands that were out inside this call, and the handler runs for each.
    ///
    /// # Errors
    ///
    /// [`SubmitError`], with `lent` handed back: `Full` with `N` leases out; `Refused` with
    /// the driver's code (`-ENOMEM`: the pair holds as many requests as it may; `-ENXIO`: it
    /// has failed); `Poisoned` after a handler's panic; `InHandler`, before any call, from
    /// inside a handler of another pair of the same controller, a callback under its admin
    /// queue, or one of its resets. A handler may not touch a sibling pair (a submit or poll
    /// would wait for a reset that waits for its own pair): a submit is refused, a poll
    /// answers `-EDEADLK`, a drop or `close` keeps the sibling for good, and a new pair is
    /// refused `EDEADLK`. Such work goes back to the poll loop. A handler's own pair takes
    /// work through [`Within`].
    ///
    /// # Safety
    ///
    /// `lib` is of the pair's world and this thread is the pair's. `at.ns` is a namespace of
    /// the pair's controller, not reset since, and `lent` is at least `at.count` of its
    /// blocks long. Over RDMA: see the type's note on a far end that stops answering.
    #[track_caller]
    pub unsafe fn read<L>(
        &mut self,
        lib: &Bound<W, L>,
        at: Blocks,
        mut lent: T,
        handler: &mut H,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_nvme_ns_cmd_read>,
        T: IoBuffer,
    {
        let (q, to) = (self.raw.as_ptr(), lent.as_mut_ptr());
        let core = &**self.core;
        self.door.dispatch::<Completed<W, H>, _>(handler, |door| {
            // No hold of another pair of the controller inside a handler: the owner's rule.
            let Ok((stamp, held)) = core.hold_submit() else {
                return Err(SubmitError::InHandler(lent));
            };
            let lease = door.lend_booked(lent)?;
            let (cb, arg) = (arrived::<W, T, H, N>, door.context(&lease));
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

    /// Writes `at.count` blocks at `at.lba` from `lent`, which is the device's until the
    /// handler is given it back. A dispatch point, as [`read`](Self::read).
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
        handler: &mut H,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_nvme_ns_cmd_write>,
        T: IoBuffer,
    {
        let (q, from) = (self.raw.as_ptr(), lent.as_mut_ptr());
        let core = &**self.core;
        self.door.dispatch::<Completed<W, H>, _>(handler, |door| {
            // No hold of another pair of the controller inside a handler: the owner's rule.
            let Ok((stamp, held)) = core.hold_submit() else {
                return Err(SubmitError::InHandler(lent));
            };
            let lease = door.lend_booked(lent)?;
            let (cb, arg) = (arrived::<W, T, H, N>, door.context(&lease));
            core.stamp(&lease, stamp);
            // SAFETY: as `read`'s.
            let code = unsafe {
                lib.spdk_nvme_ns_cmd_write(at.ns, q, from, at.lba, at.count, cb, arg, at.flags)
            };
            drop(held);
            door.settle_booked(lease, code)
        })
    }

    /// Asks the namespace to make what it has taken durable. `lent` is what the handler is
    /// given back with the completion: the command has no memory of its own, but `lent` is
    /// booked as a read's buffer is (marked posted before the submit, unposted and handed back
    /// if it is refused), so a part whose durability waits on the flush stays the device's
    /// until the controller's completion. A dispatch point, as [`read`](Self::read).
    ///
    /// # Errors
    ///
    /// As [`read`](Self::read)'s.
    ///
    /// # Safety
    ///
    /// `lib` is of the pair's world, this thread is the pair's, and `ns` is a namespace of
    /// the pair's controller, not reset since.
    #[track_caller]
    pub unsafe fn flush<L>(
        &mut self,
        lib: &Bound<W, L>,
        ns: *mut abi::spdk_nvme_ns,
        lent: T,
        handler: &mut H,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_nvme_ns_cmd_flush>,
        T: Booked,
    {
        let q = self.raw.as_ptr();
        let core = &**self.core;
        self.door.dispatch::<Completed<W, H>, _>(handler, |door| {
            // No hold of another pair of the controller inside a handler: the owner's rule.
            let Ok((stamp, held)) = core.hold_submit() else {
                return Err(SubmitError::InHandler(lent));
            };
            let lease = door.lend_booked(lent)?;
            let (cb, arg) = (arrived::<W, T, H, N>, door.context(&lease));
            core.stamp(&lease, stamp);
            // SAFETY: as `read`'s.
            let code = unsafe { lib.spdk_nvme_ns_cmd_flush(ns, q, cb, arg) };
            drop(held);
            door.settle_booked(lease, code)
        })
    }

    /// Polls the pair: the handler runs once for each command that has ended, at most `most`
    /// of them (0: as many as there are), inside this call. It answers how many, or a negated
    /// errno (`-ENXIO`: the pair has failed; `-EDEADLK`, with no call made, from inside a
    /// handler of another pair of the same controller, as for a submit).
    ///
    /// # Panics
    ///
    /// With the handler's own panic, after the driver has returned; the pair is then
    /// poisoned and refuses submits.
    ///
    /// # Safety
    ///
    /// `lib` is of the pair's world, and this thread is the pair's. Over RDMA, the admin
    /// queue was polled just before and did not fail: see the type's note.
    #[track_caller]
    pub unsafe fn poll<L>(&mut self, lib: &Bound<W, L>, most: u32, handler: &mut H) -> i32
    where
        L: Binds<spdk_nvme_qpair_process_completions>,
    {
        let (q, core) = (self.raw.as_ptr(), &**self.core);
        self.door.dispatch::<Completed<W, H>, _>(handler, |_| {
            released::<W, T, H, N>(core, || {
                // SAFETY: the pair is live, and by this function's contract the thread is
                // right; the handler is set for the callbacks the poll runs.
                unsafe { lib.spdk_nvme_qpair_process_completions(q, most) }
            })
        })
    }

    /// Polls the controller's admin queue, and then the pair unless the admin poll failed:
    /// the order that keeps a pair over RDMA from being polled once its far end is known to
    /// be gone (see the type's note). It answers the admin poll's failure (`-ENXIO`: the
    /// controller has failed; poll this pair no more, and free it), or else what
    /// [`poll`](Self::poll) answers. Both polls are inside one dispatch: an admin poll that
    /// fails the controller ends the pair's commands, and the handler is given each.
    ///
    /// It costs an admin poll for each poll of the pair, which takes the controller's lock.
    ///
    /// # Safety
    ///
    /// As [`poll`](Self::poll)'s. The callbacks of the controller's admin commands and its
    /// timeout callback are sound to run now, on this thread.
    #[track_caller]
    pub unsafe fn poll_after_admin<L>(
        &mut self,
        lib: &Bound<W, L>,
        most: u32,
        handler: &mut H,
    ) -> i32
    where
        L: Binds<spdk_nvme_ctrlr_process_admin_completions>
            + Binds<spdk_nvme_qpair_process_completions>,
    {
        let (q, c, core) = (self.raw.as_ptr(), self.controller.as_ptr(), &**self.core);
        let controller = &self.controller;
        self.door.dispatch::<Completed<W, H>, _>(handler, |_| {
            released::<W, T, H, N>(core, || {
                // The admin queue, after the pair's hold: no reset runs while it is held.
                let queue = controller.admin();
                // SAFETY: the controller is attached, since the pair holds a count of it, and
                // the driver locks it for this call; the callbacks are sound by the contract.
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

    /// Connects the pair again after a controller reset: `spdk_nvme_ctrlr_reconnect_io_qpair`,
    /// which answers 0, `-EAGAIN` (call again) or a failure. A dispatch point: where the
    /// connect fails the driver ends the commands still queued.
    ///
    /// # Safety
    ///
    /// `lib` is of the pair's world, and this thread is the pair's.
    #[track_caller]
    pub unsafe fn reconnect<L>(&mut self, lib: &Bound<W, L>, handler: &mut H) -> i32
    where
        L: Binds<spdk_nvme_ctrlr_reconnect_io_qpair>,
    {
        let (q, core, controller) = (self.raw.as_ptr(), &**self.core, &self.controller);
        self.door.dispatch::<Completed<W, H>, _>(handler, |_| {
            released::<W, T, H, N>(core, || {
                // On the PCI bus the connect sends Create CQ and Create SQ: the admin queue,
                // after the pair's hold.
                let _queue = controller.admin();
                // SAFETY: the pair is live and the thread is right, by the contract.
                unsafe { lib.spdk_nvme_ctrlr_reconnect_io_qpair(q) }
            })
        })
    }

    /// Runs `call` as a dispatch point of the pair: for a call on the pair's controller that
    /// may end the pair's commands (`spdk_nvme_ctrlr_reset`, an admin poll that fails the
    /// controller), so that the handler is given each one where it ends.
    ///
    /// Such a call disconnects **every** I/O pair of the controller, and opens only this
    /// pair's door. With several pairs, nest them, one `during` inside another, so that
    /// every pair's door is open for the call:
    ///
    /// ```text
    /// a.during(&mut on_a, || b.during(&mut on_b, || reset(ctrlr)))
    /// ```
    ///
    /// A pair left out still loses nothing (its completions wait, counted `undeclared`), but
    /// in a checked build its next dispatch point fails, as for any undeclared door.
    ///
    /// It takes no hold of the pair, since the reset it wraps holds every pair: a handler
    /// that submits from inside the reset's call would wait for that reset for ever. On the
    /// PCI bus the call runs no handler; over a fabric, the handlers it runs submit nothing.
    ///
    /// A panic of `call` unwinds through here and leaves the pair as it was: its drop is
    /// not refused afterwards.
    pub fn during<R>(&mut self, handler: &mut H, call: impl FnOnce() -> R) -> R {
        let core = &**self.core;
        self.door
            .dispatch::<Completed<W, H>, _>(handler, |_| unheld::<W, T, H, N, _>(core, call))
    }

    /// Ends the pair with its handler: the free runs, and the handler is given every command
    /// still out, as "aborted, queue deleted". It answers the ledger, in which nothing is
    /// then `abandoned`. In a forked child no call is made and what was lent is dropped.
    ///
    /// # Panics
    ///
    /// With the handler's own panic, after the pair is freed.
    pub fn close(self, handler: &mut H) -> Ledger {
        let mut this = ManuallyDrop::new(self);
        let (raw, ours) = (this.raw.as_ptr(), this.is_ours());
        // SAFETY: `this` is never used or dropped again, so the field is moved out once.
        let free = unsafe { ptr::read(&raw const this.free) };
        // SAFETY: as above; the count is given back after the free, below.
        let controller = unsafe { ptr::read(&raw const this.controller) };
        // SAFETY: as above; the core is dropped below, after the door, or kept for good.
        let core = unsafe { ptr::read(&raw const this.core) };
        // The owner's rule: inside a handler of another pair of the controller the free is
        // refused, and the pair kept for good. Kept too where a panic unwinds through here:
        // the core and the count are `ManuallyDrop`.
        let kept = ours && core.refused_here();
        if kept {
            this.door.keep();
        }
        let ledger = this.door.close::<Completed<W, H>>(
            handler,
            |_| {
                if ours && !kept {
                    super::quiesced(&controller, &core, || {
                        // SAFETY: the pair is live and is not used again: its drop does not
                        // run. The handler is set for the callbacks the free runs. It answers 0.
                        let _ = unsafe { free.always().spdk_nvme_ctrlr_free_io_qpair(raw) };
                    });
                }
            },
            super::drain::kept,
        );
        // SAFETY: as above: the door, with the custody table it owns, is dropped once.
        drop(unsafe { ptr::read(&raw const this.door) });
        if !kept {
            // The core after the door its trampolines reached: its word leaves the
            // controller's registry.
            drop(ManuallyDrop::into_inner(core));
            drop(ManuallyDrop::into_inner(controller));
        }
        ledger
    }
}

impl<W: World, L, T, H, const N: usize> Dispatches<Bound<W, L>, H> for QueuePair<W, T, Inline<H>, N>
where
    L: Binds<spdk_nvme_qpair_process_completions>,
    H: FnMut(T, Completion, &mut Within<'_, W, T, N>),
{
    unsafe fn dispatch(&mut self, lib: &Bound<W, L>, handler: &mut H) -> i32 {
        // SAFETY: by this function's contract, which is `poll`'s.
        unsafe { self.poll(lib, 0, handler) }
    }
}

impl<W: World, L, T, H, const N: usize> Turns<Bound<W, L>, H> for QueuePair<W, T, Inline<H>, N>
where
    L: Binds<spdk_nvme_qpair_process_completions>,
    H: FnMut(T, Completion, &mut Within<'_, W, T, N>),
{
    unsafe fn turn(&mut self, lib: &Bound<W, L>, sink: &mut H) -> i32 {
        // SAFETY: by this function's contract, which is `poll`'s.
        unsafe { self.poll(lib, 0, sink) }
    }
}
