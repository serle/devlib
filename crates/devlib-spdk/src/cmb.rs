//! A controller's memory buffer, mapped into the process: [`Cmb`].

use core::fmt;
use core::ptr::NonNull;
use std::collections::BTreeSet;
use std::io;
use std::sync::{Mutex, PoisonError};

use devlib::errno::EBUSY;
use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, World};

use crate::catalogue::{
    Bound, spdk_nvme_ctrlr_map_cmb, spdk_nvme_ctrlr_reserve_cmb, spdk_nvme_ctrlr_unmap_cmb,
};
use crate::controller::Controller;
use crate::error::{CreateError, DestroyError, ended, forked, unexplained};

/// The controllers whose buffer a [`Cmb`] has mapped, by address: one mapping a controller.
static MAPPED: Mutex<BTreeSet<usize>> = Mutex::new(BTreeSet::new());

/// Claims `ctrlr`'s buffer for one mapping; `false` if another has it.
fn claim(ctrlr: usize) -> bool {
    MAPPED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(ctrlr)
}

/// Gives `ctrlr`'s buffer back.
fn release(ctrlr: usize) {
    MAPPED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&ctrlr);
}

/// The mapping a [`Cmb`] counts, with the count it holds of its controller.
struct Mapped<W: World> {
    at: NonNull<u8>,
    len: usize,
    unmap: Bound<W, One<spdk_nvme_ctrlr_unmap_cmb>>,
    controller: Controller<W>,
}

// SAFETY: the mapping is device memory of the process, not of a thread; `Mapped` is reached
// only through its `Counted`, which shares it read-only and unmaps it once.
unsafe impl<W: World> Send for Mapped<W> {}
// SAFETY: as above: `&Mapped` only reads the address and the length.
unsafe impl<W: World> Sync for Mapped<W> {}

impl<W: World> Undo for Mapped<W> {
    const WHAT: &str = "SPDK controller memory buffer";
    type World = W;
    fn world(&self) -> &W {
        self.unmap.world()
    }
    fn undo(&mut self) -> Undone {
        let ctrlr = self.controller.as_ptr();
        // SAFETY: the controller is attached (this holds a count) and its buffer mapped; the
        // last count is going, so nothing of this program reaches the mapping again.
        unsafe { self.unmap.always().spdk_nvme_ctrlr_unmap_cmb(ctrlr) };
        release(ctrlr.addr());
        Undone::Done
    }
}

/// A controller memory buffer (CMB), reserved for data and mapped into the process: owned
/// and counted, unmapped when its last count is dropped.
///
/// The buffer is memory on the drive, reached across the PCI bus. A command may name it as its
/// data, so a write lands on the drive without a pass through host memory. The mapping is
/// write-combined: the host stores to it; a read is uncached and slow, and the type offers no
/// slice of it. It holds a count of its [`Controller`]; one `Cmb` a controller (a second is
/// refused `EBUSY`). `Clone` adds a count. A drop in a forked child calls nothing.
pub struct Cmb<W: World> {
    counted: Counted<Mapped<W>>,
}

impl<W: World> Cmb<W> {
    /// Reserves `ctrlr`'s whole buffer for data and maps it, holding a count of the controller.
    ///
    /// # Errors
    ///
    /// `EBUSY` before any call where another `Cmb` of the controller is mapped. The
    /// reservation's negated errno: `ENOTSUP` for a controller with no buffer, a transport
    /// without one (TCP, RDMA), or a buffer its queues are placed in. A map that fails says no
    /// reason. The controller comes back in the error.
    #[track_caller]
    pub fn map<'c, T>(
        lib: &Bound<W, T>,
        ctrlr: &'c Controller<W>,
    ) -> Result<Self, CreateError<&'c Controller<W>>>
    where
        T: Binds<spdk_nvme_ctrlr_reserve_cmb>
            + Binds<spdk_nvme_ctrlr_map_cmb>
            + Binds<spdk_nvme_ctrlr_unmap_cmb>,
    {
        let Some(creator) = Creator::over(lib.world(), [ctrlr.creator()]) else {
            return Err(CreateError {
                entry: spdk_nvme_ctrlr_reserve_cmb::ENTRY,
                spec: ctrlr,
                source: forked(),
            });
        };
        let raw = ctrlr.as_ptr();
        if !claim(raw.addr()) {
            return Err(CreateError {
                entry: spdk_nvme_ctrlr_reserve_cmb::ENTRY,
                spec: ctrlr,
                source: io::Error::from_raw_os_error(EBUSY.get()),
            });
        }
        // SAFETY: the controller is attached: `ctrlr` holds a count of it.
        let reserved = unsafe { lib.spdk_nvme_ctrlr_reserve_cmb(raw) };
        if reserved < 0 {
            release(raw.addr());
            return Err(CreateError {
                entry: spdk_nvme_ctrlr_reserve_cmb::ENTRY,
                spec: ctrlr,
                source: io::Error::from_raw_os_error(reserved.saturating_neg()),
            });
        }
        let mut len = 0;
        // SAFETY: the controller is attached and its buffer reserved; `len` is valid for the
        // write.
        let at = unsafe { lib.spdk_nvme_ctrlr_map_cmb(raw, &raw mut len) };
        let Some(at) = NonNull::new(at.cast::<u8>()) else {
            release(raw.addr());
            return Err(CreateError {
                entry: spdk_nvme_ctrlr_map_cmb::ENTRY,
                spec: ctrlr,
                source: unexplained(),
            });
        };
        Ok(Self {
            counted: Counted::with_creator(
                Mapped {
                    at,
                    len,
                    unmap: lib.only::<spdk_nvme_ctrlr_unmap_cmb>(),
                    controller: ctrlr.clone(),
                },
                creator,
            ),
        })
    }

    /// The buffer's first byte, for stores and for a command's data: never null. The host
    /// stores to it with volatile or non-temporal writes; a command that names it must
    /// complete before the `Cmb` is dropped.
    #[must_use]
    pub fn as_ptr(&self) -> NonNull<u8> {
        self.counted.at
    }

    /// How many bytes are mapped.
    #[must_use]
    pub fn len(&self) -> usize {
        self.counted.len
    }

    /// Whether nothing is mapped: never, for a buffer that mapped.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.counted.len == 0
    }

    /// The controller the buffer is on.
    #[must_use]
    pub fn controller(&self) -> &Controller<W> {
        &self.counted.controller
    }

    /// How many counts are held, this one included.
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

    /// Unmaps the buffer now.
    ///
    /// # Errors
    ///
    /// `EBUSY` while another count is held, and `EPERM` in a forked child, where no call is
    /// made; the `Cmb` comes back in the error.
    #[track_caller]
    pub fn unmap(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|mapped| {
                let ctrlr = mapped.controller.as_ptr();
                // SAFETY: the controller is attached and its buffer mapped; this is the last
                // count, and the mapping is not used again.
                unsafe { mapped.unmap.spdk_nvme_ctrlr_unmap_cmb(ctrlr) };
                release(ctrlr.addr());
                Ok(())
            })
            .map_err(|(counted, why)| {
                ended(spdk_nvme_ctrlr_unmap_cmb::ENTRY, Self { counted }, why)
            })
    }
}

impl<W: World> Clone for Cmb<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Cmb<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cmb")
            .field("at", &self.counted.at)
            .field("len", &self.len())
            .field("counts", &self.counts())
            .finish()
    }
}
