//! Memory another library exported, imported into CUDA: [`ExternalMemory`], and the buffers
//! mapped from it, [`MappedBuffer`].
//!
//! The import is Vulkan's opaque descriptor (`cuImportExternalMemory`). On success the driver
//! owns the descriptor; a failure may or may not have closed it (it did for one of the wrong
//! kind), so the descriptor is handed over through `devlib::handover` and comes back open.
//! Memory imported this way cannot be exported again as a dma-buf (measured on the A1000): a
//! card reaches it through the exporter's own dma-buf, never through CUDA.

use core::fmt;
use core::ptr;

use devlib::handover::give_up;
use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, FdOf, OpaqueFd, ShareFds, World};

use crate::abi;
use crate::catalogue::{
    Bound, cuDestroyExternalMemory, cuExternalMemoryGetMappedBuffer, cuImportExternalMemory,
    cuMemFree_v2,
};
use crate::context::Context;
use crate::error::{CallError, CreateError, CreateRefusal, DestroyError, check};

/// What [`ExternalMemory::import_opaque_fd`] imports.
#[derive(Debug)]
pub struct ExternalSpec<F> {
    /// The descriptor: another library's opaque memory export of this device.
    pub fd: OpaqueFd<F>,
    /// The memory's size in bytes, as the exporter allocated it.
    pub size: u64,
    /// Whether the exporter made the memory for one resource alone (Vulkan's dedicated
    /// allocation).
    pub dedicated: bool,
}

/// The import an [`ExternalMemory`] counts.
struct Imported<W: World> {
    raw: abi::CUexternalMemory,
    size: u64,
    context: Context<W>,
    destroy: Bound<W, One<cuDestroyExternalMemory>>,
}

// SAFETY: the driver's handles may be used from any thread; `Imported` is reached only through
// its `Counted`, which shares it read-only and undoes it once.
unsafe impl<W: World> Send for Imported<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Imported<W> {}

impl<W: World> Undo for Imported<W> {
    const WHAT: &str = "CUexternalMemory";
    type World = W;
    fn world(&self) -> &W {
        self.destroy.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the import is live and its last count is going; every buffer mapped from it
        // held a count, so none is left.
        let code = unsafe { self.destroy.always().cuDestroyExternalMemory(self.raw) };
        Undone::by_code(code.0)
    }
}

/// Another library's memory imported into a context, owned and counted.
///
/// Destroyed (`cuDestroyExternalMemory`) when its last count is dropped. It holds a count of
/// its [`Context`], and each buffer mapped from it holds a count of it.
pub struct ExternalMemory<W: World> {
    counted: Counted<Imported<W>>,
}

impl<W: World> Clone for ExternalMemory<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> ExternalMemory<W> {
    /// Imports an opaque memory descriptor into `context` (`cuImportExternalMemory`). The
    /// driver takes the descriptor on success; on a failure it comes back open in the error,
    /// whatever the driver did with the number it was given.
    ///
    /// # Errors
    ///
    /// The spec back, with: `NOT_PERMITTED` in a process that did not retain the context, and
    /// `INVALID_VALUE` for a size of zero, no call made; `Unhanded` where the world would not
    /// duplicate or give up the descriptor;
    /// the driver's refusal (`UNKNOWN` for a descriptor of another kind, observed).
    ///
    /// # Safety
    ///
    /// The descriptor names nothing the process can check: it is an opaque memory export of
    /// the context's device (Vulkan's `VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD_BIT`), of at
    /// the exported allocation's own size (`spec.size`), dedicated if `spec.dedicated` says so.
    ///
    /// No other thread places a descriptor at the top of the table (`dup2`, `dup3` or
    /// `F_DUPFD` aimed within [`RESERVE`](devlib::handover::RESERVE) of the soft
    /// `RLIMIT_NOFILE`) during the call, and fewer than the soft limit less `RESERVE`
    /// descriptors are open (else an ordinary `dup` lands there too): the number the import is
    /// given is placed there, and is closed after a failure only while it is still the same
    /// file. devlib's own imports hold one lock for this, so they never race each other.
    pub unsafe fn import_opaque_fd<T>(
        lib: &Bound<W, T>,
        context: &Context<W>,
        spec: ExternalSpec<FdOf<W>>,
    ) -> Result<Self, CreateError<ExternalSpec<FdOf<W>>>>
    where
        W: ShareFds,
        T: Binds<cuImportExternalMemory> + Binds<cuDestroyExternalMemory>,
    {
        let entry = cuImportExternalMemory::ENTRY;
        let refuse = |spec, source| {
            Err(CreateError {
                entry: cuImportExternalMemory::ENTRY,
                spec,
                source,
            })
        };
        let Some(creator) = Creator::over(lib.world(), [context.creator()]) else {
            let forked = CallError {
                entry,
                code: abi::CUresult::NOT_PERMITTED,
            };
            return refuse(spec, forked.into());
        };
        if spec.size == 0 {
            let empty = CallError {
                entry,
                code: abi::CUresult::INVALID_VALUE,
            };
            return refuse(spec, empty.into());
        }
        let current = match context.current() {
            Ok(current) => current,
            Err(e) => return refuse(spec, e.into()),
        };
        let ExternalSpec {
            fd,
            size,
            dedicated,
        } = spec;
        let given = match give_up(lib.world(), fd) {
            Ok(given) => given,
            Err((fd, e)) => {
                let spec = ExternalSpec {
                    fd,
                    size,
                    dedicated,
                };
                return refuse(spec, CreateRefusal::Unhanded(e));
            }
        };
        let desc = abi::CUDA_EXTERNAL_MEMORY_HANDLE_DESC {
            r#type: abi::CUexternalMemoryHandleType::OPAQUE_FD,
            handle: abi::CUDA_EXTERNAL_MEMORY_HANDLE_DESC_handle { fd: given.number() },
            size,
            flags: u32::from(dedicated),
            reserved: [0; 16],
        };
        let mut raw = ptr::null_mut();
        // SAFETY: the caller's contract for the descriptor; the number is the program's to
        // give; `raw` is valid for the write, and the import destroyed once, by the undo.
        let code = unsafe { lib.cuImportExternalMemory(&raw mut raw, &raw const desc) };
        drop(current);
        if let Err(e) = check(entry, code) {
            // SAFETY: the number was handed to this one import, which failed.
            let keep = unsafe { given.settle_failed(lib.world()) };
            let spec = ExternalSpec {
                fd: OpaqueFd::new(keep),
                size,
                dedicated,
            };
            return refuse(spec, e.into());
        }
        given.succeeded(lib.world());
        Ok(Self {
            counted: Counted::with_creator(
                Imported {
                    raw,
                    size,
                    context: context.clone(),
                    destroy: lib.only::<cuDestroyExternalMemory>(),
                },
                creator,
            ),
        })
    }

    /// Maps `size` bytes of the import from `offset` as device memory
    /// (`cuExternalMemoryGetMappedBuffer`). The buffer holds a count of the import, and is
    /// freed (`cuMemFree`) when its last count is dropped.
    ///
    /// # Errors
    ///
    /// `INVALID_VALUE` for a range of no bytes or past the import's size, before any call;
    /// `NOT_PERMITTED` in a forked child; the driver's refusal.
    pub fn mapped_buffer<T>(
        &self,
        lib: &Bound<W, T>,
        offset: u64,
        size: u64,
    ) -> Result<MappedBuffer<W>, CallError>
    where
        T: Binds<cuExternalMemoryGetMappedBuffer> + Binds<cuMemFree_v2>,
    {
        let entry = cuExternalMemoryGetMappedBuffer::ENTRY;
        let imported = &*self.counted;
        let inside = size > 0
            && offset
                .checked_add(size)
                .is_some_and(|end| end <= imported.size);
        if !inside {
            return Err(CallError {
                entry,
                code: abi::CUresult::INVALID_VALUE,
            });
        }
        let Some(creator) = Creator::over(lib.world(), [self.counted.creator()]) else {
            return Err(CallError {
                entry,
                code: abi::CUresult::NOT_PERMITTED,
            });
        };
        let _current = imported.context.current()?;
        let desc = abi::CUDA_EXTERNAL_MEMORY_BUFFER_DESC {
            offset,
            size,
            flags: 0,
            reserved: [0; 16],
        };
        let mut ptr = 0;
        // SAFETY: the import is live; the range was checked inside it; `ptr` is valid for the
        // write, and the buffer freed once, by its undo.
        let code = unsafe {
            lib.cuExternalMemoryGetMappedBuffer(&raw mut ptr, imported.raw, &raw const desc)
        };
        check(entry, code)?;
        Ok(MappedBuffer {
            counted: Counted::with_creator(
                Buffer {
                    ptr,
                    size,
                    memory: self.clone(),
                    free: lib.only::<cuMemFree_v2>(),
                },
                creator,
            ),
        })
    }

    /// The import as the driver names it.
    #[must_use]
    pub fn as_raw(&self) -> abi::CUexternalMemory {
        self.counted.raw
    }

    /// Its size in bytes.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.counted.size
    }

    /// Never: an import has at least one byte.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.counted.size == 0
    }

    /// How many counts are held, this one included.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// The process that imported it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// Destroys the import now, if this is its last count.
    ///
    /// # Errors
    ///
    /// The import back: `Shared` while a clone or a mapped buffer holds a count, `Forked` in a
    /// process that did not import it, or the driver's refusal.
    pub fn destroy(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|imported| {
                // SAFETY: as the undo: the last count, no buffer left.
                let code = unsafe { imported.destroy.cuDestroyExternalMemory(imported.raw) };
                check(cuDestroyExternalMemory::ENTRY, code)
            })
            .map_err(|(counted, why)| DestroyError::of(why, counted, |counted| Self { counted }))
    }
}

impl<W: World> fmt::Debug for ExternalMemory<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExternalMemory")
            .field("len", &self.len())
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}

/// The buffer a [`MappedBuffer`] counts.
struct Buffer<W: World> {
    ptr: abi::CUdeviceptr,
    size: u64,
    memory: ExternalMemory<W>,
    free: Bound<W, One<cuMemFree_v2>>,
}

impl<W: World> Undo for Buffer<W> {
    const WHAT: &str = "CUDA external buffer";
    type World = W;
    fn world(&self) -> &W {
        self.free.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the buffer was mapped from the import, which this value holds; its last
        // count is going, and no work names it (the caller's contract for what it launched).
        let code = unsafe { self.free.always().cuMemFree_v2(self.ptr) };
        Undone::by_code(code.0)
    }
}

/// Device memory mapped from an [`ExternalMemory`], owned and counted.
///
/// Freed (`cuMemFree`) when its last count is dropped, after which the import's count it holds
/// goes.
pub struct MappedBuffer<W: World> {
    counted: Counted<Buffer<W>>,
}

impl<W: World> Clone for MappedBuffer<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> MappedBuffer<W> {
    /// The device address of its first byte.
    #[must_use]
    pub fn ptr(&self) -> abi::CUdeviceptr {
        self.counted.ptr
    }

    /// Its size in bytes.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.counted.size
    }

    /// Never: a mapping has at least one byte.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.counted.size == 0
    }

    /// The import it was mapped from.
    #[must_use]
    pub fn memory(&self) -> &ExternalMemory<W> {
        &self.counted.memory
    }

    /// How many counts are held, this one included.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }
}

impl<W: World> fmt::Debug for MappedBuffer<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MappedBuffer")
            .field("ptr", &format_args!("{:#x}", self.ptr()))
            .field("len", &self.len())
            .finish_non_exhaustive()
    }
}
