//! A registration over device memory, owned and counted on the memory and the domain:
//! [`DmMr`], declared by a [`DmMrSpec`].

use core::fmt;
use core::ptr::NonNull;
use std::io;

use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{Bound, ibv_dereg_mr, reg_dm_mr};
use crate::device::Pd;
use crate::dm::Dm;
use crate::error::{CreateError, DestroyError, ended, forked, invalid};

/// A registration over device memory, declared: the domain, the memory, the range of it and
/// the card's access. The registration is addressed from 0 (`IBV_ACCESS_ZERO_BASED`, which
/// the owner adds).
pub struct DmMrSpec<'a, W: World> {
    /// The protection domain: of the memory's device.
    pub pd: &'a Pd<W>,
    /// The device memory.
    pub dm: &'a Dm<W>,
    /// Where in the memory the range starts.
    pub offset: u64,
    /// How many bytes the range has.
    pub len: usize,
    /// What the card, and through it a peer, may do to the bytes. `MW_BIND` is refused: no
    /// window binds over device memory.
    pub access: abi::ibv_access_flags,
}

impl<W: World> Clone for DmMrSpec<'_, W> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<W: World> Copy for DmMrSpec<'_, W> {}

impl<W: World> fmt::Debug for DmMrSpec<'_, W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmMrSpec")
            .field("pd", &self.pd)
            .field("dm", &self.dm)
            .field("offset", &self.offset)
            .field("len", &self.len)
            .field("access", &self.access)
            .finish()
    }
}

/// The registration a [`DmMr`] owns, with the counts it holds of its memory and domain.
struct Registered<W: World> {
    raw: NonNull<abi::ibv_mr>,
    lib: Bound<W, One<ibv_dereg_mr>>,
    /// Held so the memory is not freed while the card may reach it: dropped after the
    /// registration is.
    dm: Dm<W>,
    pd: Pd<W>,
    offset: u64,
    len: usize,
    lkey: u32,
    rkey: u32,
}

// SAFETY: the library's objects may be used from any thread; `Registered` is reached only
// through its `Counted`, which has one count (a `DmMr` is not `Clone`) and undoes it once.
unsafe impl<W: World> Send for Registered<W> {}
// SAFETY: as above: `&Registered` reads its own fields.
unsafe impl<W: World> Sync for Registered<W> {}

impl<W: World> Undo for Registered<W> {
    const WHAT: &str = "ibv_mr over ibv_dm";
    type World = W;
    fn world(&self) -> &W {
        self.lib.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the region is live, and its one owner is going.
        let code = unsafe { self.lib.always().ibv_dereg_mr(self.raw.as_ptr()) };
        Undone::by_code(code)
    }
}

/// A registration over device memory, owned: deregistered when dropped, before the counts it
/// holds of its [`Dm`] and [`Pd`] go, so the memory outlives every reach of the card's.
///
/// - Neither `Copy` nor `Clone`: one value, one registration.
/// - Addressed from 0: a request names the range's first byte by address 0
///   ([`iova`](Self::iova)).
/// - Refused before the library is called, each `EINVAL` with the spec back: no bytes; a range
///   past the memory's end; a domain of another device; `MW_BIND` in `access`, which
///   `ibv_reg_dm_mr` answers `EINVAL` for on mlx5 (probed).
/// - The drop's call is told to the world and always made; if it fails, the registration and
///   the memory under it are leaked. In a process that did not register it a drop calls
///   nothing.
pub struct DmMr<W: World> {
    counted: Counted<Registered<W>>,
}

impl<W: World> DmMr<W> {
    /// Registers `spec.len` bytes of `spec.dm` from `spec.offset` (`ibv_reg_dm_mr`), holding a
    /// count of the memory and of the domain.
    ///
    /// # Errors
    ///
    /// `EPERM` in a process that did not make the memory or the domain, and `EINVAL` for a
    /// spec refused (see the type), before any call; otherwise the provider's failure
    /// (`ENOMEM`, `EOPNOTSUPP`). The spec comes back in the error.
    ///
    /// # Safety
    ///
    /// `ops` was read (`resolve_for`) for the memory's device's context.
    #[track_caller]
    pub unsafe fn register<'a, L, T>(
        ops: &Bound<W, L>,
        lib: &Bound<W, T>,
        spec: DmMrSpec<'a, W>,
    ) -> Result<Self, CreateError<DmMrSpec<'a, W>>>
    where
        L: Binds<reg_dm_mr>,
        T: Binds<ibv_dereg_mr>,
    {
        let entry = reg_dm_mr::ENTRY;
        let refuse = |source: io::Error| CreateError {
            entry,
            spec,
            source,
        };
        let Some(creator) = Creator::over(ops.world(), [spec.pd.creator(), spec.dm.creator()])
        else {
            return Err(refuse(forked()));
        };
        let inside = usize::try_from(spec.offset)
            .ok()
            .and_then(|offset| offset.checked_add(spec.len))
            .is_some_and(|end| end <= spec.dm.len());
        let same_device = spec.pd.device().context() == spec.dm.device().context();
        let binds = spec.access.bits() & abi::ibv_access_flags::MW_BIND.bits() != 0;
        if spec.len == 0 || !inside || !same_device || binds {
            return Err(refuse(invalid()));
        }
        let access = spec.access.bits() | abi::ibv_access_flags::ZERO_BASED.bits();
        // SAFETY: the domain and the memory are live (the spec borrows counts of both) and of
        // the table's context, by this function's contract and the device check; the range is
        // inside the allocation (checked); the registration is deregistered before the
        // memory is freed (it holds the memory's count, dropped after the undo).
        let made = unsafe {
            ops.reg_dm_mr(
                spec.pd.as_non_null().as_ptr(),
                spec.dm.as_ptr(),
                spec.offset,
                spec.len,
                access,
            )
        };
        let Some(raw) = NonNull::new(made) else {
            return Err(refuse(io::Error::last_os_error()));
        };
        // SAFETY: the library answered a live `ibv_mr`.
        let region = unsafe { raw.read() };
        Ok(Self {
            counted: Counted::with_creator(
                Registered {
                    raw,
                    lib: lib.only::<ibv_dereg_mr>(),
                    dm: spec.dm.clone(),
                    pd: spec.pd.clone(),
                    offset: spec.offset,
                    len: spec.len,
                    lkey: region.lkey,
                    rkey: region.rkey,
                },
                creator,
            ),
        })
    }

    /// Deregisters now. Once it answers `Ok` the card reaches the memory no more.
    ///
    /// # Errors
    ///
    /// `EPERM` in a process that did not register it; otherwise the library's failure. The
    /// registration comes back in the error.
    pub fn deregister(self) -> Result<(), DestroyError<Self>> {
        let entry = ibv_dereg_mr::ENTRY;
        self.counted
            .end(|region| {
                // SAFETY: the region is live and this is its one owner; on success it is not
                // used again.
                let code = unsafe { region.lib.ibv_dereg_mr(region.raw.as_ptr()) };
                if code == 0 {
                    Ok(())
                } else {
                    Err(io::Error::from_raw_os_error(code))
                }
            })
            .map_err(|(counted, why)| ended(entry, Self { counted }, why))
    }

    /// The raw `ibv_mr`, never null. Never pass it to `ibv_dereg_mr`: drop the `DmMr`.
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::ibv_mr {
        self.counted.raw.as_ptr()
    }

    /// The address the card knows the range's first byte by: 0.
    #[must_use]
    pub const fn iova(&self) -> u64 {
        0
    }

    /// Where in the device memory the range starts.
    #[must_use]
    pub fn offset(&self) -> u64 {
        self.counted.offset
    }

    /// How many bytes are registered.
    #[must_use]
    pub fn len(&self) -> usize {
        self.counted.len
    }

    /// Whether no bytes are registered: never, a registration has at least one.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.counted.len == 0
    }

    /// The key this side's own requests name the range by.
    #[must_use]
    pub fn lkey(&self) -> u32 {
        self.counted.lkey
    }

    /// The key a peer names the range by.
    #[must_use]
    pub fn rkey(&self) -> u32 {
        self.counted.rkey
    }

    /// The device memory under it.
    #[must_use]
    pub fn dm(&self) -> &Dm<W> {
        &self.counted.dm
    }

    /// The protection domain it is in.
    #[must_use]
    pub fn pd(&self) -> &Pd<W> {
        &self.counted.pd
    }

    /// The process that registered it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }
}

impl<W: World> fmt::Debug for DmMr<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmMr")
            .field("raw", &self.counted.raw)
            .field("offset", &self.counted.offset)
            .field("len", &self.counted.len)
            .field("lkey", &self.counted.lkey)
            .field("rkey", &self.counted.rkey)
            .finish_non_exhaustive()
    }
}
