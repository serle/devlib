//! An attached controller, owned: [`Controller`], declared by a [`ControllerSpec`].

use core::fmt;
use core::mem::size_of;
use core::ptr::{self, NonNull};
use std::io;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};

use devlib::errno::{EBUSY, EIO};
use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use devlib_dpdk::ShareError;
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{Bound, spdk_nvme_connect, spdk_nvme_ctrlr_reset, spdk_nvme_detach};
use crate::env::Env;
use crate::error::{CreateError, DestroyError, ended, forked, unexplained};
use crate::memory_domain::Asked;
use crate::pcie::{CONTROLLER, Detach};
use crate::resets::{Mark, Resets};

/// A controller, declared: where it is, and its options.
#[derive(Clone, Copy)]
pub struct ControllerSpec<'a> {
    /// Where the controller is, as `spdk_nvme_transport_id_parse` filled it.
    pub trid: &'a abi::spdk_nvme_transport_id,
    /// Its options, as `spdk_nvme_ctrlr_get_default_ctrlr_opts` filled them and the caller
    /// changed them; `None` for the defaults.
    pub opts: Option<&'a abi::spdk_nvme_ctrlr_opts>,
}

impl fmt::Debug for ControllerSpec<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ControllerSpec")
            .field("trtype", &self.trid.trtype)
            .field("opts", &self.opts.is_some())
            .finish_non_exhaustive()
    }
}

/// Why a [`Controller`] was not attached. The spec comes back in each.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AttachError<'a> {
    /// The first controller on the PCI bus, while a registered range is shared with another
    /// library of the program's EAL: refused before any call, and nothing changed. SPDK maps
    /// every registered range when its first PCI device arrives, and would stop at this one,
    /// leaving those after it unmapped. Attach again once the range's
    /// [`Registration`](crate::Registration) and its other reach (a `DmaMap` of devlib-dpdk's)
    /// are both gone; or attach the drive before sharing a range.
    #[error(
        "{at:#x} + {len:#x} is registered and shared with another library: the first controller \
         on the PCI bus is not attached"
    )]
    RangeShared {
        /// The spec, as given.
        spec: ControllerSpec<'a>,
        /// The range's first byte.
        at: usize,
        /// Its length.
        len: usize,
    },
    /// The refusal of the process check (`EPERM`) or of the library.
    #[error("{0}")]
    Refused(CreateError<ControllerSpec<'a>>),
}

impl<'a> AttachError<'a> {
    /// The spec that was asked for.
    #[must_use]
    pub fn into_spec(self) -> ControllerSpec<'a> {
        self.into_parts().0
    }

    /// The spec, and why: `EBUSY` for a shared range, `EPERM` in a forked child, or the library's
    /// failure, which has no reason.
    #[must_use]
    pub fn into_parts(self) -> (ControllerSpec<'a>, io::Error) {
        match self {
            Self::RangeShared { spec, .. } => (spec, io::Error::from_raw_os_error(EBUSY.get())),
            Self::Refused(e) => e.into_parts(),
        }
    }
}

/// Drops the spec.
impl From<AttachError<'_>> for io::Error {
    fn from(e: AttachError<'_>) -> Self {
        e.into_parts().1
    }
}

/// A controller's admin queue, held ([`Controller::admin`]).
pub(crate) struct Admin<'a> {
    holder: &'a Mutex<Option<ThreadId>>,
    /// The program's callbacks under the admin queue may not touch a pair of the controller.
    _mark: Mark,
    _guard: MutexGuard<'a, ()>,
}

impl Drop for Admin<'_> {
    fn drop(&mut self) {
        // Before the guard, a field, unlocks.
        *self.holder.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// The attachment a [`Controller`] counts.
struct Attached<W: World> {
    raw: NonNull<abi::spdk_nvme_ctrlr>,
    detach: Bound<W, One<spdk_nvme_detach>>,
    /// The env layer the controller was attached in: not ended while it is attached.
    env: Env<W>,
    resets: Resets,
    /// The admin queue: held by every admin command this crate sends and polls (a drain's
    /// Delete SQ and Delete CQ), by a pair's allocation and free (SPDK's Create and Delete
    /// commands), by an admin poll, and by a reset from its quiet begin until its epoch is
    /// stored. Cold path: one mutex.
    admin: Mutex<()>,
    /// The thread holding `admin`, so that a second take on it is refused, not a deadlock.
    admin_holder: Mutex<Option<ThreadId>>,
    /// On the PCI bus: the controller's queues are its own, deleted by admin commands.
    pcie: bool,
    /// The transport's memory domain, as last asked, with the reset generation it is of.
    asked: Mutex<Option<Asked>>,
}

// SAFETY: a controller is the driver's own structure, which it locks for the calls threads
// make on it together; nothing of it belongs to the thread that attached it. `Attached` is
// reached only through its `Counted`, which shares it read-only and undoes it once.
unsafe impl<W: World> Send for Attached<W> {}
// SAFETY: as above: `&Attached` only reads the pointer.
unsafe impl<W: World> Sync for Attached<W> {}

impl<W: World> Attached<W> {
    /// Takes the controller out of the env layer's count before its owner detaches it: `EBUSY`
    /// where the detach would take a shared range from its other reach.
    fn leaves(&self) -> io::Result<()> {
        if self.pcie {
            self.env
                .pcie_leaves()
                .map_err(|_| io::Error::from_raw_os_error(EBUSY.get()))?;
        }
        Ok(())
    }
}

impl<W: World> Undo for Attached<W> {
    const WHAT: &str = CONTROLLER;
    type World = W;
    fn world(&self) -> &W {
        self.detach.world()
    }
    fn undo(&mut self) -> Undone {
        let detach = Detach {
            raw: self.raw,
            detach: self.detach.only::<spdk_nvme_detach>(),
        };
        if !self.pcie {
            return detach.run();
        }
        // A detach that waits is the env layer's from here, and this value is done with: it
        // must let its count of the layer go, or the layer would hold a count of itself.
        self.env.pcie_dropped(detach)
    }
}

/// An attached controller, owned and counted: detached when its last count is dropped.
///
/// | At the last count's drop | What happens |
/// |---|---|
/// | in the process that attached it | `spdk_nvme_detach`, which waits for the controller's shutdown; the call is told to the world and always made |
/// | in a forked child | nothing |
///
/// It holds a count of its [`Env`], and every [`QueuePair`](crate::QueuePair) holds a count of
/// it, so pairs and controller drop in any order and the detach comes after the last pair.
/// `Clone` adds a count.
///
/// A pair that was forgotten (`mem::forget`) is not freed and keeps its count: the controller
/// is then never detached by a drop.
///
/// On the PCI bus, over the program's own EAL ([`Env::over`]), the last controller's detach waits
/// while a range registered in the env layer is shared with another library (a `DmaMap` of
/// devlib-dpdk's over a [`Registration`](crate::Registration)): when its last PCI device leaves,
/// SPDK unmaps every registered range from the container, and the other library's device would
/// lose it. The last count's drop then leaves the controller attached, and whichever comes first
/// detaches it: the end of the last such registration, on the thread that ends it, or another
/// controller's attach; the same drive is not attached again before. [`detach`](Self::detach) and
/// [`into_raw`](Self::into_raw) are refused `EBUSY` instead. Controllers attached through the raw
/// rows are not counted.
///
/// And there the first controller is not attached while a registered range is shared
/// ([`AttachError::RangeShared`]): SPDK maps every registered range as its first PCI device
/// arrives, and would stop at the shared one. So whether a drive attaches depends on the order a
/// program works in: attach the drive first, then share its ranges.
///
/// It may be sent to another thread and shared: the driver locks a controller for what
/// threads do to it together (making and freeing pairs, polling its admin queue).
///
/// Over a fabric, a second `Controller` for the same place is the same controller of the
/// driver's, counted by the driver: both owners hold one admin queue and one set of namespaces,
/// and the controller is detached when the last of them is. On the PCI bus a second attach of
/// an attached drive is refused: clone the `Controller` instead.
pub struct Controller<W: World> {
    counted: Counted<Attached<W>>,
}

impl<W: World> Controller<W> {
    /// Attaches the controller `spec` declares in `env`, and waits until it is ready: on the
    /// calling thread, for as long as the drive or the network takes.
    ///
    /// # Errors
    ///
    /// [`AttachError::RangeShared`] for the first controller on the PCI bus while a registered
    /// range is shared, and no call is made (a fabric's controller is never refused so);
    /// [`AttachError::Refused`]: `EPERM` in a process that did not start `env` (a forked child),
    /// and no call is made, or the library's failure, which has no reason ([`CreateError`]):
    /// nothing listens there, the name is no subsystem's, no machine has the address. The spec
    /// comes back in the error.
    ///
    /// # Safety
    ///
    /// The options, where given, came from `spdk_nvme_ctrlr_get_default_ctrlr_opts` with this
    /// structure's size.
    #[track_caller]
    pub unsafe fn new<'a, T>(
        lib: &Bound<W, T>,
        env: &Env<W>,
        spec: ControllerSpec<'a>,
    ) -> Result<Self, AttachError<'a>>
    where
        T: Binds<spdk_nvme_connect> + Binds<spdk_nvme_detach>,
    {
        let failed = |spec, source| {
            AttachError::Refused(CreateError {
                entry: spdk_nvme_connect::ENTRY,
                spec,
                source,
            })
        };
        let Some(creator) = Creator::over(lib.world(), [env.creator()]) else {
            return Err(failed(spec, forked()));
        };
        let (opts, size) = spec.opts.map_or((ptr::null(), 0), |opts| {
            (ptr::from_ref(opts), size_of::<abi::spdk_nvme_ctrlr_opts>())
        });
        let pcie = spec.trid.trtype == abi::spdk_nvme_transport_type::PCIE;
        let arrival = match pcie.then(|| env.pcie_arrives()).transpose() {
            Ok(arrival) => arrival,
            Err(ShareError::Shared { at, len, .. }) => {
                return Err(AttachError::RangeShared { spec, at, len });
            }
            Err(_) => return Err(failed(spec, forked())),
        };
        // SAFETY: the env layer is started (`env` holds it); the options are the caller's
        // contract; both structures are valid for the call, and the driver copies what it
        // keeps.
        let raw = unsafe { lib.spdk_nvme_connect(ptr::from_ref(spec.trid), opts, size) };
        let Some(raw) = NonNull::new(raw) else {
            return Err(failed(spec, unexplained()));
        };
        let attached = Self {
            counted: Counted::with_creator(
                Attached {
                    raw,
                    detach: lib.only::<spdk_nvme_detach>(),
                    env: env.clone(),
                    resets: Resets::default(),
                    admin: Mutex::new(()),
                    admin_holder: Mutex::new(None),
                    pcie,
                    asked: Mutex::new(None),
                },
                creator,
            ),
        };
        if let Some(arrival) = arrival {
            arrival.attached();
        }
        Ok(attached)
    }

    /// The raw controller, never null, for the calls not wrapped here. Never pass it to
    /// `spdk_nvme_detach`: drop the `Controller` instead.
    ///
    /// The raw rows' rule: a disconnect or reset made through raw calls (`spdk_nvme_ctrlr_reset`,
    /// or `spdk_nvme_ctrlr_disconnect` and whatever reconnect follows it) is finished, the
    /// controller connected again or marked failed, before any safe call of this crate is made
    /// on the controller, and none runs during one. Two calls are sound on a controller left
    /// disconnected: [`rdma_domain`](Self::rdma_domain), which checks the admin queue first and
    /// answers `None` (SPDK's own answer would read the connection that is gone), and the drop.
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::spdk_nvme_ctrlr {
        self.counted.raw.as_ptr()
    }

    /// The env layer it was attached in.
    #[must_use]
    pub fn env(&self) -> &Env<W> {
        &self.counted.env
    }

    /// How many counts are held: this one, its clones, and its pairs.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// The process that made it: the one whose last count undoes it, and the one that may
    /// make anything over it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// Whether the controller is on this machine's PCI bus, where a pair's queues are
    /// deleted by admin commands.
    #[must_use]
    pub fn is_pcie(&self) -> bool {
        self.counted.pcie
    }

    /// The transport's memory domain as last asked ([`rdma_domain`](Self::rdma_domain)).
    pub(crate) fn asked_cell(&self) -> &Mutex<Option<Asked>> {
        &self.counted.asked
    }

    /// The controller's resets, for its pairs' stamps.
    pub(crate) fn resets(&self) -> &Resets {
        &self.counted.resets
    }

    /// How many resets this crate started on the controller: the stamp a command submitted
    /// now carries.
    #[must_use]
    pub fn resets_started(&self) -> u64 {
        self.counted.resets.started()
    }

    /// The reset epoch: the generation of the last reset whose `CSTS.RDY = 0` was read. A
    /// software abort of a command stamped below it ends its part [`Ended::Reset`], on every
    /// pair of the controller.
    ///
    /// [`Ended::Reset`]: devlib::lease::Ended::Reset
    #[must_use]
    pub fn epoch(&self) -> u64 {
        self.counted.resets.read()
    }

    /// Resets the controller (`spdk_nvme_ctrlr_reset`) and, where it answers 0, stores the
    /// epoch: SPDK re-enables a controller only after its state machine read `CSTS.RDY = 0`
    /// (`NVME_CTRLR_STATE_DISABLE_WAIT_FOR_READY_0` in SPDK 26.01), so a reset that answers 0
    /// is a read of `RDY = 0`, and no command submitted before it began moves data any more.
    /// Every pair's software aborts of such commands end their parts `Reset` at that pair's
    /// next poll. It answers the reset's generation.
    ///
    /// A reset SPDK starts itself (a timeout handler) moves no epoch: its aborts stay
    /// `Synthesized`. SPDK also answers 0, without resetting, for a reset asked while one is
    /// already under way; so this crate runs its own resets one at a time (a second waits for
    /// the first to end, then makes its own), and the contract below excludes any other,
    /// which is why a 0 here is this call's own read of `RDY = 0`.
    ///
    /// # Errors
    ///
    /// `EBUSY` before any call on a thread inside a handler of a pair of the controller, a
    /// callback under its admin queue, or the callbacks of one of its resets (the owner's rule:
    /// it would wait for itself). The reset's failure: `ENXIO`, or `EIO` for its bare -1 (the
    /// controller did not come back). No epoch is stored.
    ///
    /// # Safety
    ///
    /// As `spdk_nvme_ctrlr_reset`'s, that no other thread uses the controller or a pair of it
    /// during the call: this crate keeps it itself, since the reset holds every pair of the
    /// controller and its admin queue from before its count moves until its epoch is stored
    /// (each submit, poll, allocation and free of a [`QueuePair`](crate::QueuePair), and each
    /// admin command or admin poll of this crate, on another thread waits). What it cannot
    /// hold is left to the caller: no other thread uses the controller or a pair through the
    /// raw rows (`as_ptr`) during the call, and nothing else resets it meanwhile (no reset of
    /// SPDK's own, as a timeout callback may start, is under way). Every pair of the driver's
    /// controller was made over this `Controller` or a clone of it: a second `Controller`
    /// attached to the same place keeps its own epoch. It is not made from a thread that a
    /// holder of a pair of the controller waits for: the reset waits for every holder.
    ///
    /// On the PCI bus no pair's callback runs inside the call: SPDK aborts a pair's commands
    /// at that pair's next poll or submit (`nvme_qpair_check_enabled`), so the pair's door
    /// need not be open. Over a fabric the reset tears each connection down inside the call,
    /// running its pairs' callbacks there: make it inside every pair's `during`.
    #[track_caller]
    pub unsafe fn reset<T: Binds<spdk_nvme_ctrlr_reset>>(
        &self,
        lib: &Bound<W, T>,
    ) -> io::Result<u64> {
        let resets = &self.counted.resets;
        let busy = || Err(io::Error::from_raw_os_error(EBUSY.get()));
        // Inside a handler of a pair of the controller, under its admin queue, or inside one of
        // its resets, the reset would wait for itself: the owner's rule refuses it.
        if resets.refuses(None) || self.admin_held_here() {
            return busy();
        }
        // Another reset under way: wait for it to end, then make this one.
        let generation = resets.begin_after_others();
        // The reset's own callbacks (SPDK's aborts of admin commands, a fabric's handlers)
        // run under this mark: they may not touch a pair of the controller.
        let mark = resets.mark(None);
        // Pairs first, then the admin queue: whoever holds the admin queue waits for no pair.
        let Some(admin) = self.admin() else {
            resets.failed();
            return busy();
        };
        // SAFETY: the controller is attached; the rest by this function's contract.
        let code = unsafe { lib.spdk_nvme_ctrlr_reset(self.as_ptr()) };
        if code != 0 {
            resets.failed();
            return Err(io::Error::from_raw_os_error(if code == -1 {
                EIO.get()
            } else {
                code.saturating_neg()
            }));
        }
        resets.quiet(generation);
        drop(admin);
        drop(mark);
        Ok(generation)
    }

    /// Whether this thread holds the admin queue.
    fn admin_held_here(&self) -> bool {
        *self
            .counted
            .admin_holder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            == Some(thread::current().id())
    }

    /// The admin queue, held until the answer drops: `None` where this thread holds it
    /// already (a callback of its own admin poll), which may go on under that hold. Taken
    /// after any pair's hold, never before one: whoever holds it waits for no pair.
    pub(crate) fn admin(&self) -> Option<Admin<'_>> {
        if self.admin_held_here() {
            return None;
        }
        let guard = self
            .counted
            .admin
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *self
            .counted
            .admin_holder
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(thread::current().id());
        Some(Admin {
            holder: &self.counted.admin_holder,
            _mark: self.counted.resets.mark(None),
            _guard: guard,
        })
    }

    /// Detaches the controller now, waiting for its shutdown.
    ///
    /// # Errors
    ///
    /// `EBUSY` while a pair or a clone holds a count, or where it is the env layer's last on the
    /// PCI bus and a registered range is shared (see [`Controller`]), and `EPERM` in a forked
    /// child, where no call is made; the library's failure, `ENOMEM`. The controller comes back in
    /// the error, still attached and whole ([`DestroyError`]).
    #[track_caller]
    pub fn detach(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|attached| {
                attached.leaves()?;
                // SAFETY: the controller is attached, this is its last count, and no pair of
                // it is left: each holds a count. On success it is not used again.
                let code = unsafe { attached.detach.spdk_nvme_detach(attached.raw.as_ptr()) };
                if code == 0 {
                    if attached.pcie {
                        attached.env.pcie_left();
                    }
                    Ok(())
                } else {
                    if attached.pcie {
                        attached.env.pcie_stayed();
                    }
                    Err(io::Error::from_raw_os_error(code.saturating_neg()))
                }
            })
            .map_err(|(counted, why)| ended(spdk_nvme_detach::ENTRY, Self { counted }, why))
    }

    /// Gives the controller up without detaching it, for a program that detaches it itself
    /// (`spdk_nvme_detach_async`, then polls), with the count of the env layer it was attached
    /// in: hold the [`Env`] until the detach is done, since the controller's queues live in the
    /// layer's memory.
    ///
    /// The layer is not told when that detach is done. So, of a controller on the PCI bus that was
    /// the last one, the registered ranges are from then on closed to other reaches whenever no
    /// `Controller` is attached on the bus.
    ///
    /// # Errors
    ///
    /// As [`detach`](Self::detach)'s refusals before its call: the controller comes back.
    pub fn into_raw(self) -> Result<(*mut abi::spdk_nvme_ctrlr, Env<W>), DestroyError<Self>> {
        let raw = self.as_ptr();
        let env = self.counted.env.clone();
        self.counted
            .end(|attached| attached.leaves())
            .map(|()| (raw, env))
            .map_err(|(counted, why)| ended(spdk_nvme_detach::ENTRY, Self { counted }, why))
    }
}

impl<W: World> Clone for Controller<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Controller<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Controller")
            .field("raw", &self.counted.raw)
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}
