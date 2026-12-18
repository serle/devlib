//! Reads and writes whose buffers the device reaches through a memory domain of the program's
//! own (`spdk_nvme_ns_cmd_read_ext`, `spdk_nvme_ns_cmd_write_ext`): `read_in` and `write_in`,
//! on a polled pair and an inline one.
//!
//! The capability is the transport's: an RDMA controller offers a memory domain
//! ([`Controller::rdma_domain`](crate::Controller::rdma_domain)), and SPDK's RDMA transport
//! asks the I/O's domain to translate each buffer, posting the address and keys it answers. A
//! pair keeps its controller's answer while the controller's reset generation stands, and asks
//! again after a reset; where no RDMA domain is offered (a drive on the PCI bus, TCP) such a
//! submit is refused `-EOPNOTSUPP` before any call. A failed controller is refused `-ENXIO`,
//! by devlib where the pair asks again, or by SPDK at the submit where it answers from its
//! kept answer. A domain made over a protection domain the transport does not post in is
//! refused `-ESTALE` before any call: the transport's protection domain is its RDMA device's
//! and outlives resets, so this marks a device removed, or a reconnect through another
//! device; a program keeps its domain across ordinary resets.
//!
//! Facts of the transports this was measured on, which a program sizes for: an E810's RDMA
//! queue pairs take fewer requests than SPDK's defaults (a target refused to create one,
//! `EINVAL`, until `io_queue_size` was 8 and `io_queue_requests` 16); and SPDK 26.01 uses freed
//! memory when a poll reaps a failed RDMA completion (SPDK issue 3830), which an E810 turns into
//! the process's death, so a translation that names memory the far end cannot reach must not
//! be relied on to fail cleanly.

use devlib::Binds;
use devlib::errno::{EINVAL, EOPNOTSUPP, ESTALE};
use devlib::lease::{Inline, Polled, SubmitError};
use worldports::World;

use super::inline::{Completed, Within, arrived};
use super::judge::Core;
use super::polled::queued;
use super::{Completion, QueuePair};
use crate::catalogue::{Bound, spdk_nvme_ns_cmd_read_ext, spdk_nvme_ns_cmd_write_ext};
use crate::controller::Controller;
use crate::memory_domain::{DomainRows, MemoryDomain, Translate};
use crate::payload::{Blocks, IoBuffer};

/// Whether `domain` is one the pair's controller posts in now: its transport offers an RDMA
/// domain at the current reset generation, over `domain`'s protection domain. The answer is
/// kept in the pair's core while the generation stands, so the hot path makes no call.
///
/// # Errors
///
/// The negated errno the submit is refused with: `-EOPNOTSUPP`, `-ENXIO`, `-EBUSY` (as
/// [`Controller::rdma_domain`]'s `None`), `-EPERM` in a forked child that has to ask,
/// `-ESTALE` for another protection domain.
fn admits<W: World, L: DomainRows, X: Translate>(
    lib: &Bound<W, L>,
    core: &Core,
    ctrlr: &Controller<W>,
    domain: &MemoryDomain<W, X>,
) -> Result<(), i32> {
    let asked = match core.asked.get() {
        Some(asked) if asked.is_now(ctrlr.resets()) => asked,
        _ => {
            let asked = ctrlr.asked(lib)?;
            core.asked.set(Some(asked));
            asked
        }
    };
    match asked.pd() {
        None => Err(-EOPNOTSUPP.get()),
        Some(pd) if pd != domain.pd() => Err(-ESTALE.get()),
        Some(_) => Ok(()),
    }
}

/// Which extended command.
#[derive(Clone, Copy)]
enum Way {
    Read,
    Write,
}

/// Submits `way` of `at` with `buffer` through `domain`'s options in the lease's slot.
///
/// # Safety
///
/// As the extended submits' contracts; `q` is the pair's, live; the callback and its argument
/// are the pair's table's.
#[expect(
    clippy::too_many_arguments,
    reason = "the command's own arguments, gathered by its two callers"
)]
unsafe fn submit<W: World, L>(
    lib: &Bound<W, L>,
    way: Way,
    q: *mut crate::abi::spdk_nvme_qpair,
    at: Blocks,
    buffer: *mut core::ffi::c_void,
    opts: Option<*mut crate::abi::spdk_nvme_ns_cmd_ext_io_opts>,
    cb: crate::abi::spdk_nvme_cmd_cb,
    arg: *mut core::ffi::c_void,
) -> i32
where
    L: Binds<spdk_nvme_ns_cmd_read_ext> + Binds<spdk_nvme_ns_cmd_write_ext>,
{
    let Some(opts) = opts else {
        return -EINVAL.get();
    };
    match way {
        // SAFETY: by this function's contract; the options live in the pair's core until the
        // command ends.
        Way::Read => unsafe {
            lib.spdk_nvme_ns_cmd_read_ext(at.ns, q, buffer, at.lba, at.count, cb, arg, opts)
        },
        // SAFETY: as above.
        Way::Write => unsafe {
            lib.spdk_nvme_ns_cmd_write_ext(at.ns, q, buffer, at.lba, at.count, cb, arg, opts)
        },
    }
}

impl<W: World, T, const N: usize> QueuePair<W, T, Polled, N> {
    /// Reads `at.count` blocks at `at.lba` into `lent`, which the device reaches through
    /// `domain` (its translator answers the address and keys the transport posts), and which
    /// is the device's until [`next`](Self::next) hands it back.
    ///
    /// # Errors
    ///
    /// As [`read`](Self::read)'s, and `Refused`: `-EOPNOTSUPP` before any call where the
    /// controller offers no RDMA memory domain, `-ENXIO` where it is failed or its admin queue
    /// is disconnected (by devlib before any call where the pair asks again, otherwise by SPDK
    /// at the submit), `-ESTALE` where `domain` is over another protection domain than the
    /// one the transport posts in. The transport's protection domain is its RDMA device's and
    /// outlives a reset; only a device's removal, or a reconnect through another device,
    /// changes it. `-EBUSY` where the pair asks on a thread that holds the admin queue, and
    /// `-EPERM` where it asks in a forked child, whose pair is the parent's and not to be used.
    ///
    /// # Safety
    ///
    /// As [`read`](Self::read)'s, and: `domain`'s translator answers `lent`'s bytes with a
    /// registration that covers them, and a count of it is held until the command ends (SPDK
    /// may translate when it posts a queued command).
    ///
    /// A reset made through the raw rows moves no generation, which devlib cannot see: the pair
    /// keeps the protection domain it was last told. That goes wrong only where the reconnect
    /// went through another RDMA device. The command then names keys of the old device, and
    /// the far end's access fails (in SPDK 26.01 a process abort, issue 3830). No memory of
    /// this process is reached wrongly. After such a reset, reset through
    /// [`reset`](Controller::reset) before the next extended submit.
    #[track_caller]
    pub unsafe fn read_in<L, X: Translate>(
        &mut self,
        lib: &Bound<W, L>,
        at: Blocks,
        domain: &MemoryDomain<W, X>,
        lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_nvme_ns_cmd_read_ext> + Binds<spdk_nvme_ns_cmd_write_ext> + DomainRows,
        T: IoBuffer,
    {
        // SAFETY: by this function's contract.
        unsafe { self.polled_in(lib, Way::Read, at, domain, lent) }
    }

    /// Writes `at.count` blocks at `at.lba` from `lent`, through `domain`. As
    /// [`read_in`](Self::read_in).
    ///
    /// # Errors
    ///
    /// As [`read_in`](Self::read_in)'s.
    ///
    /// # Safety
    ///
    /// As [`read_in`](Self::read_in)'s.
    #[track_caller]
    pub unsafe fn write_in<L, X: Translate>(
        &mut self,
        lib: &Bound<W, L>,
        at: Blocks,
        domain: &MemoryDomain<W, X>,
        lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_nvme_ns_cmd_read_ext> + Binds<spdk_nvme_ns_cmd_write_ext> + DomainRows,
        T: IoBuffer,
    {
        // SAFETY: by this function's contract.
        unsafe { self.polled_in(lib, Way::Write, at, domain, lent) }
    }

    /// # Safety
    ///
    /// As [`read_in`](Self::read_in)'s.
    unsafe fn polled_in<L, X: Translate>(
        &mut self,
        lib: &Bound<W, L>,
        way: Way,
        at: Blocks,
        domain: &MemoryDomain<W, X>,
        mut lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_nvme_ns_cmd_read_ext> + Binds<spdk_nvme_ns_cmd_write_ext> + DomainRows,
        T: IoBuffer,
    {
        let (q, buffer) = (self.raw.as_ptr(), lent.as_mut_ptr());
        let core = &**self.core;
        let ctrlr = &self.controller;
        self.door.turn(|door| {
            // No hold of another pair of the controller inside a handler: the owner's rule.
            let Ok((stamp, held)) = core.hold_submit() else {
                return Err(SubmitError::InHandler(lent));
            };
            // Under the hold no reset of this crate starts: the transport's answer stands
            // until the command is posted.
            if let Err(code) = admits(lib, core, ctrlr, domain) {
                return Err(SubmitError::Refused { code, lent });
            }
            let lease = door.lend_booked(lent)?;
            let (cb, arg) = (queued::<T, N>, door.context(&lease));
            core.stamp(&lease, stamp);
            let opts = core.ext_opts(&lease, domain.as_ptr(), domain.context(), at.flags);
            // SAFETY: the pair is live and the callback is this table's; the rest by this
            // function's contract.
            let code = unsafe { submit(lib, way, q, at, buffer, opts, cb, arg) };
            drop(held);
            door.settle_booked(lease, code)
        })
    }
}

impl<W: World, T, H, const N: usize> QueuePair<W, T, Inline<H>, N>
where
    H: FnMut(T, Completion, &mut Within<'_, W, T, N>),
{
    /// Reads `at.count` blocks at `at.lba` into `lent` through `domain`, which is the device's
    /// until the handler is given it back. A dispatch point, as [`read`](Self::read).
    ///
    /// # Errors
    ///
    /// As [`read`](Self::read)'s, and `Refused`: `-EOPNOTSUPP` before any call where the
    /// controller offers no RDMA memory domain, `-ENXIO` where it is failed or its admin queue
    /// is disconnected (by devlib before any call where the pair asks again, otherwise by SPDK
    /// at the submit), `-ESTALE` where `domain` is over another protection domain than the
    /// one the transport posts in. The transport's protection domain is its RDMA device's and
    /// outlives a reset; only a device's removal, or a reconnect through another device,
    /// changes it. `-EBUSY` where the pair asks on a thread that holds the admin queue, and
    /// `-EPERM` where it asks in a forked child, whose pair is the parent's and not to be used.
    ///
    /// # Safety
    ///
    /// As [`read`](Self::read)'s, and as the polled pair's `read_in` for `domain`.
    #[track_caller]
    pub unsafe fn read_in<L, X: Translate>(
        &mut self,
        lib: &Bound<W, L>,
        at: Blocks,
        domain: &MemoryDomain<W, X>,
        lent: T,
        handler: &mut H,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_nvme_ns_cmd_read_ext> + Binds<spdk_nvme_ns_cmd_write_ext> + DomainRows,
        T: IoBuffer,
    {
        // SAFETY: by this function's contract.
        unsafe { self.inline_in(lib, Way::Read, at, domain, lent, handler) }
    }

    /// Writes `at.count` blocks at `at.lba` from `lent` through `domain`. As
    /// [`read_in`](Self::read_in).
    ///
    /// # Errors
    ///
    /// As [`read_in`](Self::read_in)'s.
    ///
    /// # Safety
    ///
    /// As [`read_in`](Self::read_in)'s.
    #[track_caller]
    pub unsafe fn write_in<L, X: Translate>(
        &mut self,
        lib: &Bound<W, L>,
        at: Blocks,
        domain: &MemoryDomain<W, X>,
        lent: T,
        handler: &mut H,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_nvme_ns_cmd_read_ext> + Binds<spdk_nvme_ns_cmd_write_ext> + DomainRows,
        T: IoBuffer,
    {
        // SAFETY: by this function's contract.
        unsafe { self.inline_in(lib, Way::Write, at, domain, lent, handler) }
    }

    /// # Safety
    ///
    /// As [`read_in`](Self::read_in)'s.
    unsafe fn inline_in<L, X: Translate>(
        &mut self,
        lib: &Bound<W, L>,
        way: Way,
        at: Blocks,
        domain: &MemoryDomain<W, X>,
        mut lent: T,
        handler: &mut H,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_nvme_ns_cmd_read_ext> + Binds<spdk_nvme_ns_cmd_write_ext> + DomainRows,
        T: IoBuffer,
    {
        let (q, buffer) = (self.raw.as_ptr(), lent.as_mut_ptr());
        let core = &**self.core;
        let ctrlr = &self.controller;
        self.door.dispatch::<Completed<W, H>, _>(handler, |door| {
            // No hold of another pair of the controller inside a handler: the owner's rule.
            let Ok((stamp, held)) = core.hold_submit() else {
                return Err(SubmitError::InHandler(lent));
            };
            // Under the hold no reset of this crate starts: the transport's answer stands
            // until the command is posted.
            if let Err(code) = admits(lib, core, ctrlr, domain) {
                return Err(SubmitError::Refused { code, lent });
            }
            let lease = door.lend_booked(lent)?;
            let (cb, arg) = (arrived::<W, T, H, N>, door.context(&lease));
            core.stamp(&lease, stamp);
            let opts = core.ext_opts(&lease, domain.as_ptr(), domain.context(), at.flags);
            // SAFETY: as the polled pair's.
            let code = unsafe { submit(lib, way, q, at, buffer, opts, cb, arg) };
            drop(held);
            door.settle_booked(lease, code)
        })
    }
}
