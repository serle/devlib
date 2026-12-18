//! Device memory made by pieces, owned and counted: [`VmmAllocation`], one `cuMemCreate`
//! mapped whole at an address range of its own.
//!
//! An allocation is the unit a card's registration and a dma-buf name: a dma-buf of device
//! memory reaches the whole allocation it lies in, so exporting is offered for a whole
//! allocation only ([`VmmAllocation::export_dma_buf`]), never for a range inside one.

use core::ffi::c_int;
use core::{fmt, mem, ptr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, DmaBuf, FdOf, HandBackError, LendFd, OpaqueFd, Os, ShareFds, World};

use crate::abi;
use crate::catalogue::{
    Bound, cuMemAddressFree, cuMemAddressReserve, cuMemCreate, cuMemExportToShareableHandle,
    cuMemGetAllocationGranularity, cuMemGetHandleForAddressRange, cuMemImportFromShareableHandle,
    cuMemMap, cuMemRelease, cuMemSetAccess, cuMemUnmap,
};
use crate::context::Context;
use crate::error::{CallError, DestroyError, check};

/// Where an allocation's memory is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Location {
    /// The context's device.
    Device,
    /// Host memory on the NUMA node numbered so, which the device reaches over the bus.
    HostNuma(i32),
}

/// The label of a VMM allocation's POSIX-descriptor export (`cuMemExportToShareableHandle`):
/// what [`VmmAllocation::import_opaque_fd`] imports.
#[derive(Debug)]
pub enum Shareable {}

/// What [`VmmAllocation::new`] makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VmmSpec {
    /// At least this many bytes: the size is rounded up to the device's granularity (2 MiB on
    /// current GPUs).
    pub size: usize,
    /// Where the memory is.
    pub location: Location,
    /// Whether the allocation may be exported as a POSIX descriptor
    /// (`requestedHandleTypes`), for another process to import.
    pub exportable: bool,
    /// Whether an RDMA card may reach it (`gpuDirectRDMACapable`).
    pub rdma: bool,
}

/// The mapped allocation a [`VmmAllocation`] counts.
struct Mapped<W: World> {
    context: Context<W>,
    handle: abi::CUmemGenericAllocationHandle,
    ptr: abi::CUdeviceptr,
    size: usize,
    unmap: Bound<W, One<cuMemUnmap>>,
    release: Bound<W, One<cuMemRelease>>,
    free: Bound<W, One<cuMemAddressFree>>,
    /// Whether it was made exportable as a POSIX descriptor.
    exportable: bool,
    /// How far an undo got: a later one resumes here rather than undoing a piece twice.
    stage: Stage,
}

/// The pieces of a [`Mapped`] already undone, in their order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Mapped,
    Unmapped,
    Released,
    Freed,
}

// SAFETY: the driver's handles may be used from any thread; `Mapped` is reached only through
// its `Counted`, which shares it read-only and undoes it once.
unsafe impl<W: World> Send for Mapped<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Mapped<W> {}

impl<W: World> Mapped<W> {
    /// Unmaps, releases and gives the range back, in the order that keeps each piece valid,
    /// through the `always()` view (for the drop) or the refusable one (for `free`). The first
    /// refusal stops it; the stage reached is kept, and a later call resumes from it.
    fn unmake(&mut self, always: bool) -> Result<(), CallError> {
        let (ptr, size) = (self.ptr, self.size);
        // Each call below: the range is mapped to the allocation, no work names it (the last
        // count is going), and each piece is undone once, in this order.
        if self.stage < Stage::Unmapped {
            let unmapped = if always {
                // SAFETY: as above.
                unsafe { self.unmap.always().cuMemUnmap(ptr, size) }
            } else {
                // SAFETY: as above.
                unsafe { self.unmap.cuMemUnmap(ptr, size) }
            };
            check(cuMemUnmap::ENTRY, unmapped)?;
            self.stage = Stage::Unmapped;
        }
        if self.stage < Stage::Released {
            let released = if always {
                // SAFETY: as above: the allocation is mapped nowhere now.
                unsafe { self.release.always().cuMemRelease(self.handle) }
            } else {
                // SAFETY: as above.
                unsafe { self.release.cuMemRelease(self.handle) }
            };
            check(cuMemRelease::ENTRY, released)?;
            self.stage = Stage::Released;
        }
        let freed = if always {
            // SAFETY: as above: nothing is mapped in the range.
            unsafe { self.free.always().cuMemAddressFree(ptr, size) }
        } else {
            // SAFETY: as above.
            unsafe { self.free.cuMemAddressFree(ptr, size) }
        };
        check(cuMemAddressFree::ENTRY, freed)?;
        self.stage = Stage::Freed;
        Ok(())
    }
}

impl<W: World> Undo for Mapped<W> {
    const WHAT: &str = "CUDA mapped range";
    type World = W;
    fn world(&self) -> &W {
        self.unmap.world()
    }
    fn undo(&mut self) -> Undone {
        match self.unmake(true) {
            Ok(()) => Undone::Done,
            // A piece is left in the driver: the context's count is kept with it.
            Err(e) => Undone::Refused(i64::from(e.code.0)),
        }
    }
}

/// One `cuMemCreate` allocation, mapped whole at a range of its own: owned and counted.
///
/// The context's device may read and write it. The last count's drop undoes it: unmapped,
/// released, the range given back.
///
/// It holds a count of its [`Context`]. `Clone` adds a count; a drop in a process that did not
/// make it (a forked child) calls nothing.
pub struct VmmAllocation<W: World> {
    counted: Counted<Mapped<W>>,
}

/// An allocation's half-made pieces, undone in reverse if a later step is refused.
struct Pieces<'l, W: World, T>
where
    T: Binds<cuMemUnmap> + Binds<cuMemRelease> + Binds<cuMemAddressFree>,
{
    lib: &'l Bound<W, T>,
    ptr: abi::CUdeviceptr,
    size: usize,
    handle: Option<abi::CUmemGenericAllocationHandle>,
    mapped: bool,
}

impl<W: World, T> Drop for Pieces<'_, W, T>
where
    T: Binds<cuMemUnmap> + Binds<cuMemRelease> + Binds<cuMemAddressFree>,
{
    fn drop(&mut self) {
        if self.mapped {
            // SAFETY: the range is mapped, and nothing has used it.
            let _code = unsafe { self.lib.always().cuMemUnmap(self.ptr, self.size) };
        }
        if let Some(handle) = self.handle {
            // SAFETY: the allocation is live and mapped nowhere.
            let _code = unsafe { self.lib.always().cuMemRelease(handle) };
        }
        // SAFETY: the range is reserved, and nothing is mapped in it.
        let _code = unsafe { self.lib.always().cuMemAddressFree(self.ptr, self.size) };
    }
}

impl<W: World> VmmAllocation<W> {
    /// Allocates `spec.size` bytes (rounded up to the granularity) where `spec.location`
    /// says, reserves a range of the same size, maps the allocation there whole and lets the
    /// context's device read and write it.
    ///
    /// # Errors
    ///
    /// `NOT_PERMITTED` in a process that did not retain the context (a forked child), and no
    /// call is made. Otherwise the first refusal; whatever was made before it is undone.
    /// `INVALID_VALUE` for a size of zero, `NOT_SUPPORTED` where the device has no such memory
    /// or cannot export or reach it as asked, `OUT_OF_MEMORY`.
    #[track_caller]
    pub fn new<T>(lib: &Bound<W, T>, context: &Context<W>, spec: VmmSpec) -> Result<Self, CallError>
    where
        T: Binds<cuMemGetAllocationGranularity>
            + Binds<cuMemAddressReserve>
            + Binds<cuMemCreate>
            + Binds<cuMemMap>
            + Binds<cuMemSetAccess>
            + Binds<cuMemUnmap>
            + Binds<cuMemRelease>
            + Binds<cuMemAddressFree>,
    {
        let refused = |code| CallError {
            entry: cuMemCreate::ENTRY,
            code,
        };
        let Some(creator) = Creator::over(lib.world(), [context.creator()]) else {
            return Err(refused(abi::CUresult::NOT_PERMITTED));
        };
        if spec.size == 0 {
            return Err(refused(abi::CUresult::INVALID_VALUE));
        }
        let location = match spec.location {
            Location::Device => abi::CUmemLocation {
                r#type: abi::CUmemLocationType::DEVICE,
                id: context.device().0,
            },
            Location::HostNuma(node) => abi::CUmemLocation {
                r#type: abi::CUmemLocationType::HOST_NUMA,
                id: node,
            },
        };
        let mut prop = abi::CUmemAllocationProp {
            r#type: abi::CUmemAllocationType::PINNED,
            location,
            ..Default::default()
        };
        if spec.exportable {
            prop.requestedHandleTypes = abi::CUmemAllocationHandleType::POSIX_FILE_DESCRIPTOR;
        }
        prop.allocFlags.gpuDirectRDMACapable = u8::from(spec.rdma);
        let _current = context.current()?;
        let mut granularity = 0;
        let minimum = abi::CUmemAllocationGranularity_flags::MINIMUM;
        // SAFETY: `granularity` is valid for the write and `prop` for the read.
        let sized = unsafe {
            lib.cuMemGetAllocationGranularity(&raw mut granularity, &raw const prop, minimum)
        };
        check(cuMemGetAllocationGranularity::ENTRY, sized)?;
        let size = spec
            .size
            .checked_next_multiple_of(granularity.max(1))
            .ok_or_else(|| refused(abi::CUresult::INVALID_VALUE))?;
        let mut ptr = 0;
        // SAFETY: `ptr` is valid for the write; the range is given back once, by `Pieces` or
        // the undo.
        let reserved = unsafe { lib.cuMemAddressReserve(&raw mut ptr, size, 0, 0, 0) };
        check(cuMemAddressReserve::ENTRY, reserved)?;
        let mut pieces = Pieces {
            lib,
            ptr,
            size,
            handle: None,
            mapped: false,
        };
        let mut handle = 0;
        // SAFETY: `handle` is valid for the write and `prop` for the read; the allocation is
        // released once.
        check(cuMemCreate::ENTRY, unsafe {
            lib.cuMemCreate(&raw mut handle, size, &raw const prop, 0)
        })?;
        pieces.handle = Some(handle);
        Self::placed(lib, context, creator, pieces, spec.exportable)
    }

    /// Maps the allocation `pieces` holds over the range it reserved, lets the context's device
    /// read and write it, and owns the result.
    fn placed<T>(
        lib: &Bound<W, T>,
        context: &Context<W>,
        creator: Creator,
        mut pieces: Pieces<'_, W, T>,
        exportable: bool,
    ) -> Result<Self, CallError>
    where
        T: Binds<cuMemMap>
            + Binds<cuMemSetAccess>
            + Binds<cuMemUnmap>
            + Binds<cuMemRelease>
            + Binds<cuMemAddressFree>,
    {
        let (ptr, size) = (pieces.ptr, pieces.size);
        let Some(handle) = pieces.handle else {
            return Err(CallError {
                entry: cuMemMap::ENTRY,
                code: abi::CUresult::INVALID_VALUE,
            });
        };
        // SAFETY: the range is reserved and unmapped, and the allocation is live and of its
        // size.
        check(cuMemMap::ENTRY, unsafe {
            lib.cuMemMap(ptr, size, 0, handle, 0)
        })?;
        pieces.mapped = true;
        let access = abi::CUmemAccessDesc {
            location: abi::CUmemLocation {
                r#type: abi::CUmemLocationType::DEVICE,
                id: context.device().0,
            },
            flags: abi::CUmemAccess_flags::READWRITE,
        };
        // SAFETY: the range is mapped, and `access` is one description, valid for the read.
        check(cuMemSetAccess::ENTRY, unsafe {
            lib.cuMemSetAccess(ptr, size, &raw const access, 1)
        })?;
        mem::forget(pieces);
        Ok(Self {
            counted: Counted::with_creator(
                Mapped {
                    context: context.clone(),
                    handle,
                    ptr,
                    size,
                    unmap: lib.only::<cuMemUnmap>(),
                    release: lib.only::<cuMemRelease>(),
                    free: lib.only::<cuMemAddressFree>(),
                    exportable,
                    stage: Stage::Mapped,
                },
                creator,
            ),
        })
    }

    /// Imports an allocation another process (or this one) exported as a POSIX descriptor
    /// (`cuMemImportFromShareableHandle`), and maps it whole at a range of its own, as
    /// [`new`](Self::new) does. The call takes no ownership of the descriptor, on success or
    /// failure, so it is borrowed and stays the caller's to close; only
    /// [`ExternalMemory::import_opaque_fd`](crate::ExternalMemory::import_opaque_fd)'s success
    /// hands a descriptor to the driver.
    ///
    /// The import exports again as a dma-buf, which a card registers (measured on the A1000),
    /// but not as a POSIX descriptor: the driver refuses that (`INVALID_VALUE`), so
    /// [`export_opaque_fd`](Self::export_opaque_fd) refuses it first.
    ///
    /// # Errors
    ///
    /// `NOT_PERMITTED` in a process that did not retain the context, with no call made;
    /// `INVALID_VALUE` for a size of zero, before any call. Otherwise the first refusal;
    /// whatever was made before it is undone.
    ///
    /// # Safety
    ///
    /// `size` is the exported allocation's size, [`len`](Self::len) at its exporter, which the
    /// descriptor does not tell (driver 580 refuses any other, longer or shorter). The label
    /// says the descriptor is a VMM allocation's export, which
    /// [`export_opaque_fd`](Self::export_opaque_fd) puts on it; a descriptor received from
    /// another process is labelled by its receiver, under this same promise.
    #[track_caller]
    pub unsafe fn import_opaque_fd<T>(
        lib: &Bound<W, T>,
        context: &Context<W>,
        fd: &OpaqueFd<FdOf<W>, Shareable>,
        size: usize,
    ) -> Result<Self, CallError>
    where
        W: ShareFds,
        T: Binds<cuMemImportFromShareableHandle>
            + Binds<cuMemAddressReserve>
            + Binds<cuMemMap>
            + Binds<cuMemSetAccess>
            + Binds<cuMemUnmap>
            + Binds<cuMemRelease>
            + Binds<cuMemAddressFree>,
    {
        let entry = cuMemImportFromShareableHandle::ENTRY;
        let refused = |code| CallError { entry, code };
        let Some(creator) = Creator::over(lib.world(), [context.creator()]) else {
            return Err(refused(abi::CUresult::NOT_PERMITTED));
        };
        if size == 0 {
            return Err(refused(abi::CUresult::INVALID_VALUE));
        }
        let lent = fd
            .lend_fd()
            .map_err(|_| refused(abi::CUresult::INVALID_VALUE))?;
        let _current = context.current()?;
        let mut ptr = 0;
        // SAFETY: `ptr` is valid for the write; the range is given back once, by `Pieces` or
        // the undo.
        let reserved = unsafe { lib.cuMemAddressReserve(&raw mut ptr, size, 0, 0, 0) };
        check(cuMemAddressReserve::ENTRY, reserved)?;
        let mut pieces = Pieces {
            lib,
            ptr,
            size,
            handle: None,
            mapped: false,
        };
        let mut handle = 0;
        let number: c_int = lent.as_raw_fd();
        // SAFETY: the POSIX handle type takes the descriptor's number cast to the pointer
        // argument; it is only read, and stays the caller's. `handle` is valid for the write
        // and released once.
        check(entry, unsafe {
            lib.cuMemImportFromShareableHandle(
                &raw mut handle,
                ptr::without_provenance_mut(number.cast_unsigned() as usize),
                abi::CUmemAllocationHandleType::POSIX_FILE_DESCRIPTOR,
            )
        })?;
        pieces.handle = Some(handle);
        // The driver refuses an import's own POSIX export (`INVALID_VALUE`, seen on the A1000):
        // it is passed on as the descriptor it came by, or as a dma-buf.
        Self::placed(lib, context, creator, pieces, false)
    }

    /// Exports the allocation as a POSIX descriptor (`cuMemExportToShareableHandle`), labelled
    /// [`Shareable`] and adopted into the world: what
    /// [`import_opaque_fd`](Self::import_opaque_fd) takes, in this process or another one the
    /// descriptor is passed to. A new descriptor each call; it holds the allocation until it
    /// closes.
    ///
    /// # Errors
    ///
    /// `NOT_SUPPORTED` for an allocation not made `exportable`, or itself an import, before any
    /// call; `NOT_PERMITTED`
    /// in a forked child; the driver's refusal; `NoDescriptor` where it answered success with
    /// a negative number; the world's refusal to adopt the descriptor, which comes back open.
    pub fn export_opaque_fd<T>(
        &self,
        lib: &Bound<W, T>,
    ) -> Result<OpaqueFd<FdOf<W>, Shareable>, ExportError>
    where
        T: Binds<cuMemExportToShareableHandle>,
    {
        let entry = cuMemExportToShareableHandle::ENTRY;
        let mapped = &*self.counted;
        if !mapped.exportable {
            return Err(CallError {
                entry,
                code: abi::CUresult::NOT_SUPPORTED,
            }
            .into());
        }
        let _current = mapped.context.current()?;
        let mut fd: c_int = -1;
        let kind = abi::CUmemAllocationHandleType::POSIX_FILE_DESCRIPTOR;
        // SAFETY: the POSIX handle is an `int`, which `fd` is valid for the write of; the
        // allocation is live and was made exportable.
        let code = unsafe {
            lib.cuMemExportToShareableHandle((&raw mut fd).cast(), mapped.handle, kind, 0)
        };
        check(entry, code)?;
        if fd < 0 {
            return Err(ExportError::NoDescriptor(fd));
        }
        // SAFETY: the driver answered a new descriptor, which is this call's to close, once.
        let owned = unsafe { OwnedFd::from_raw_fd(fd) };
        let fd = self.counted.world().os().adopt_fd(owned)?;
        // SAFETY: the descriptor is this allocation's own export, which the label names.
        Ok(unsafe { OpaqueFd::new(fd).label::<Shareable>() })
    }

    /// Undoes the allocation now: unmapped, released, its range given back.
    ///
    /// # Errors
    ///
    /// [`DestroyError`] with the allocation back: `Shared` while a clone holds a count, `Forked` in
    /// a process that did not make it, or the first refusal, whose entry names the piece that
    /// stopped it. Past a refused `cuMemUnmap` the range is no longer mapped: no work may name
    /// [`ptr`](Self::ptr) again. A later `free`, or the last count's drop, resumes from the
    /// piece that was refused.
    pub fn free(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|mapped| mapped.unmake(false))
            .map_err(|(counted, why)| DestroyError::of(why, counted, |counted| Self { counted }))
    }

    /// Exports the whole allocation as a dma-buf (`cuMemGetHandleForAddressRange`), adopted
    /// into the world: what an RDMA card's registration or another device's import takes.
    ///
    /// The dma-buf holds the memory itself: it stays valid after the allocation is freed,
    /// until its last descriptor closes.
    ///
    /// # Errors
    ///
    /// The driver's refusal (`NOT_SUPPORTED` where the kernel module exports no dma-buf: the
    /// open module does, the proprietary one does not); the world's refusal to adopt the
    /// descriptor, which comes back open; `NoDescriptor` where it answered success with a
    /// negative number.
    pub fn export_dma_buf<T>(&self, lib: &Bound<W, T>) -> Result<DmaBuf<FdOf<W>>, ExportError>
    where
        T: Binds<cuMemGetHandleForAddressRange>,
    {
        let mapped = &*self.counted;
        let _current = mapped.context.current()?;
        let mut fd: c_int = -1;
        let kind = abi::CUmemRangeHandleType::DMA_BUF_FD;
        // SAFETY: the handle is an `int`, which `fd` is valid for the write of, and the range
        // is the whole mapped allocation.
        let code = unsafe {
            lib.cuMemGetHandleForAddressRange(
                (&raw mut fd).cast(),
                mapped.ptr,
                mapped.size,
                kind,
                0,
            )
        };
        check(cuMemGetHandleForAddressRange::ENTRY, code)?;
        if fd < 0 {
            return Err(ExportError::NoDescriptor(fd));
        }
        // SAFETY: the driver answered a new descriptor, which is this call's to close, once.
        let owned = unsafe { OwnedFd::from_raw_fd(fd) };
        let fd = self.counted.world().os().adopt_fd(owned)?;
        Ok(DmaBuf::from_exported(fd, mapped.size))
    }

    /// The device address of the allocation's first byte.
    #[must_use]
    pub fn ptr(&self) -> abi::CUdeviceptr {
        self.counted.ptr
    }

    /// Its size in bytes: the size asked for, rounded up to the granularity.
    #[must_use]
    pub fn len(&self) -> usize {
        self.counted.size
    }

    /// Never: an allocation has at least one granule.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        false
    }

    /// The context it was made in.
    #[must_use]
    pub fn context(&self) -> &Context<W> {
        &self.counted.context
    }

    /// The driver's handle of the allocation, for calls this crate makes no owner for.
    #[must_use]
    pub fn handle(&self) -> abi::CUmemGenericAllocationHandle {
        self.counted.handle
    }

    /// How many counts are held: this one and its clones.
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
}

impl<W: World> Clone for VmmAllocation<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for VmmAllocation<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VmmAllocation")
            .field("ptr", &format_args!("{:#x}", self.ptr()))
            .field("len", &self.len())
            .field("counts", &self.counts())
            .finish()
    }
}

/// A dma-buf export that did not happen.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// The driver refused.
    #[error(transparent)]
    Refused(#[from] CallError),
    /// The world did not adopt the descriptor; it comes back, open.
    #[error("the world did not adopt the dma-buf's descriptor")]
    Unadopted(#[from] HandBackError<OwnedFd>),
    /// The driver answered success with no descriptor (this negative number).
    #[error("the driver answered success with no descriptor ({0})")]
    NoDescriptor(i32),
}
