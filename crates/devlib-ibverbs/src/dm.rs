//! Memory on the device itself, owned and counted: [`Dm`], and its copies' refusal,
//! [`CopyError`].

use core::ffi::c_void;
use core::fmt;
use core::ptr::NonNull;
use std::io;

use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{Bound, alloc_dm, free_dm, memcpy_from_dm, memcpy_to_dm};
use crate::device::Device;
use crate::error::{CreateError, DestroyError, ended, forked};

/// The granule of a copy between the host and device memory: an offset and a length are
/// whole multiples of it.
///
/// mlx5 copies whole 32-bit words: its `ibv_memcpy_to_dm` and `ibv_memcpy_from_dm` refuse
/// any other offset or length with `EINVAL` (probed on the ConnectX-6 Lx). The copies here
/// refuse such a range before the provider is called, on every provider.
pub const COPY_GRANULE: usize = 4;

/// Why a copy between the host and device memory was not made: the range, refused before
/// the provider is called, or the provider's own failure.
#[derive(Debug, thiserror::Error)]
pub enum CopyError {
    /// The offset or the length is not a whole multiple of [`COPY_GRANULE`].
    #[error("a copy of device memory is whole 4-byte words: offset {offset}, length {len}")]
    Unaligned {
        /// Where in the memory the copy was to start.
        offset: usize,
        /// How many bytes it was to copy.
        len: usize,
    },
    /// The range reaches past the allocation's end.
    #[error("offset {offset} and length {len} reach past the {size} bytes allocated")]
    OutOfRange {
        /// Where in the memory the copy was to start.
        offset: usize,
        /// How many bytes it was to copy.
        len: usize,
        /// How many bytes are allocated.
        size: usize,
    },
    /// The provider's failure, or `EPERM` in a process that did not allocate the memory.
    #[error(transparent)]
    Refused(#[from] io::Error),
}

/// The allocation a [`Dm`] counts, with the count it holds of its device.
struct Allocated<W: World> {
    raw: NonNull<abi::ibv_dm>,
    size: usize,
    free: Bound<W, One<free_dm>>,
    device: Device<W>,
}

// SAFETY: the memory is the device's, named by a pointer the library allocated; any thread
// may copy to and from it, and it is freed once, by the last count.
unsafe impl<W: World> Send for Allocated<W> {}
// SAFETY: `&Dm` reads only the pointer and the size; the copies are the provider's, which
// serialises them itself.
unsafe impl<W: World> Sync for Allocated<W> {}

impl<W: World> Undo for Allocated<W> {
    const WHAT: &str = "ibv_dm";
    type World = W;
    fn world(&self) -> &W {
        self.free.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the memory is live and its last count is going; this process allocated it.
        let code = unsafe { self.free.always().free_dm(self.raw.as_ptr()) };
        Undone::by_code(code)
    }
}

/// Memory on the device itself, owned and counted: freed when its last count is dropped.
///
/// On a ConnectX this is MEMIC, a small store on the card (128 KiB on the ConnectX-6 Lx,
/// `max_dm_size`). The host reaches it only through [`copy_in`](Self::copy_in) and
/// [`copy_out`](Self::copy_out), in whole 4-byte words; the device reaches it through a
/// registration over it, addressed from 0. A provider without it (irdma) answers
/// `EOPNOTSUPP`.
///
/// - It holds a count of its [`Device`]. `Clone` adds a count.
/// - The drop's call is told to the world and always made; if it fails, the memory is
///   leaked. In a process that did not allocate it a drop calls nothing.
pub struct Dm<W: World> {
    counted: Counted<Allocated<W>>,
}

impl<W: World> Dm<W> {
    /// Allocates `len` bytes of `device`'s memory, holding a count of it.
    ///
    /// # Errors
    ///
    /// `EPERM` in a process that did not open the device, before any call; otherwise the
    /// provider's failure: `EOPNOTSUPP` from one without device memory, `ENOMEM` past what is
    /// free, `EINVAL` past `max_dm_size`. The device comes back in the error.
    ///
    /// # Safety
    ///
    /// `ops` was read for `device`'s context.
    #[track_caller]
    pub unsafe fn new<'d, L>(
        ops: &Bound<W, L>,
        device: &'d Device<W>,
        len: usize,
    ) -> Result<Self, CreateError<&'d Device<W>>>
    where
        L: Binds<alloc_dm> + Binds<free_dm>,
    {
        let Some(creator) = Creator::over(ops.world(), [device.creator()]) else {
            return Err(CreateError {
                entry: alloc_dm::ENTRY,
                spec: device,
                source: forked(),
            });
        };
        let mut attr = abi::ibv_alloc_dm_attr {
            length: len,
            log_align_req: 0,
            comp_mask: 0,
        };
        // SAFETY: the context is open (`device` holds a count) and the table's, by this
        // function's contract; `attr` is valid for the read.
        let made = unsafe { ops.alloc_dm(device.context().as_ptr(), &raw mut attr) };
        let Some(raw) = NonNull::new(made) else {
            return Err(CreateError {
                entry: alloc_dm::ENTRY,
                spec: device,
                source: io::Error::last_os_error(),
            });
        };
        Ok(Self {
            counted: Counted::with_creator(
                Allocated {
                    raw,
                    size: len,
                    free: ops.only::<free_dm>(),
                    device: device.clone(),
                },
                creator,
            ),
        })
    }

    /// The allocation, for reading its copy table (`resolve_for`) and for a registration
    /// over it. Never pass it to `free_dm`: drop the `Dm` instead.
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::ibv_dm {
        self.counted.raw.as_ptr()
    }

    /// How many bytes are allocated.
    #[must_use]
    pub fn len(&self) -> usize {
        self.counted.size
    }

    /// Whether nothing is allocated.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.counted.size == 0
    }

    /// The device the memory is on.
    #[must_use]
    pub fn device(&self) -> &Device<W> {
        &self.counted.device
    }

    /// How many counts are held, this one included.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// The process that allocated it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// Checks a copy's range: whole words, inside the allocation, in the allocating process.
    fn range(&self, offset: usize, len: usize) -> Result<(), CopyError> {
        if !offset.is_multiple_of(COPY_GRANULE) || !len.is_multiple_of(COPY_GRANULE) {
            return Err(CopyError::Unaligned { offset, len });
        }
        let size = self.len();
        if offset.checked_add(len).is_none_or(|end| end > size) {
            return Err(CopyError::OutOfRange { offset, len, size });
        }
        if !self.creator().has_current_pid(self.counted.free.world()) {
            return Err(CopyError::Refused(forked()));
        }
        Ok(())
    }

    /// Copies `from` into the memory at `offset`.
    ///
    /// # Errors
    ///
    /// [`CopyError::Unaligned`] or [`CopyError::OutOfRange`] before any call;
    /// [`CopyError::Refused`] for the provider's failure, or `EPERM` in a forked child.
    ///
    /// # Safety
    ///
    /// `copies` was read for this memory ([`as_ptr`](Self::as_ptr)).
    #[track_caller]
    pub unsafe fn copy_in<L>(
        &self,
        copies: &Bound<W, L>,
        offset: usize,
        from: &[u8],
    ) -> Result<(), CopyError>
    where
        L: Binds<memcpy_to_dm>,
    {
        self.range(offset, from.len())?;
        // SAFETY: the memory is live (this holds a count) and the table's, by this function's
        // contract; the range is inside it and `from` is valid for the read.
        let code = unsafe {
            copies.memcpy_to_dm(
                self.as_ptr(),
                offset as u64,
                from.as_ptr().cast::<c_void>(),
                from.len(),
            )
        };
        if code == 0 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(code).into())
        }
    }

    /// Copies the memory at `offset` into `to`, all of it.
    ///
    /// # Errors
    ///
    /// As [`copy_in`](Self::copy_in)'s.
    ///
    /// # Safety
    ///
    /// As [`copy_in`](Self::copy_in)'s.
    #[track_caller]
    pub unsafe fn copy_out<L>(
        &self,
        copies: &Bound<W, L>,
        offset: usize,
        to: &mut [u8],
    ) -> Result<(), CopyError>
    where
        L: Binds<memcpy_from_dm>,
    {
        self.range(offset, to.len())?;
        // SAFETY: as `copy_in`'s, with `to` valid for the write.
        let code = unsafe {
            copies.memcpy_from_dm(
                to.as_mut_ptr().cast::<c_void>(),
                self.as_ptr(),
                offset as u64,
                to.len(),
            )
        };
        if code == 0 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(code).into())
        }
    }

    /// Frees the memory now.
    ///
    /// # Errors
    ///
    /// `EBUSY` while another count is held, and no call is made; `EPERM` in a process that did
    /// not allocate it; or the provider's failure (`EBUSY` while a registration over it is
    /// live). The memory comes back in the error, whole.
    #[track_caller]
    pub fn free(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|held| {
                // SAFETY: the memory is live and this is its last count; on success it is not
                // used again.
                let code = unsafe { held.free.free_dm(held.raw.as_ptr()) };
                if code == 0 {
                    Ok(())
                } else {
                    Err(io::Error::from_raw_os_error(code))
                }
            })
            .map_err(|(counted, why)| ended(free_dm::ENTRY, Self { counted }, why))
    }
}

impl<W: World> Clone for Dm<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Dm<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dm")
            .field("raw", &self.counted.raw)
            .field("len", &self.len())
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}
