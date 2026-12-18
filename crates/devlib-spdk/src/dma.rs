//! Memory a command may name, owned: [`Dma`], declared by a [`DmaSpec`].

use core::ffi::c_int;
use core::fmt;
use core::mem::ManuallyDrop;
use core::ptr::NonNull;

use devlib::{Binds, One};
use worldports::{Call, Os, Pid, World};

use crate::abi;
use crate::catalogue::{Bound, spdk_free, spdk_zmalloc};
use crate::error::{CreateError, invalid, spent, unexplained};

/// A buffer, declared: how long, how aligned, and from which NUMA node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaSpec {
    /// How many bytes: more than none. A command's buffer is a whole number of blocks.
    pub len: usize,
    /// The alignment, a power of two. Anything up to a cache line, 64 bytes, is a cache
    /// line. A drive wants its page size, 4096.
    pub align: usize,
    /// The NUMA node the memory comes from; `None` for any.
    pub node: Option<u32>,
}

/// A zeroed buffer of the env layer's memory, owned: it is freed when dropped.
///
/// It is memory a device may be given, on every transport: what `spdk_nvme_ns_cmd_read` and
/// `spdk_nvme_ns_cmd_write` take as their payload.
///
/// | At the drop | What happens |
/// |---|---|
/// | in the process that allocated it | `spdk_free`; the call is told to the world and always made |
/// | in a forked child | nothing |
///
/// SPDK keeps no count of the commands that name a buffer, so this type cannot know whether
/// one is still out: that is the caller's to hold, by [`new`](Self::new)'s contract.
/// [`as_slice`](Self::as_slice) and [`as_mut_slice`](Self::as_mut_slice) are safe on that
/// contract, taken once. The type has no state for "a command names it", as a registered
/// region of another family may have, because nothing would drive one: a command takes the
/// buffer as a bare address, and its end is a callback inside a poll, not a call this type
/// sees.
///
/// Neither `Copy` nor `Clone`: one value, one buffer.
///
/// ```compile_fail,E0599
/// fn two<W: worldports::World>(buf: devlib_spdk::Dma<W>) {
///     let _ = (buf.clone(), buf);
/// }
/// ```
pub struct Dma<W: World> {
    raw: NonNull<u8>,
    len: usize,
    free: Bound<W, One<spdk_free>>,
    made_by: Pid,
}

// SAFETY: the env layer's memory is the process's: any thread may read it, write it and free
// it.
unsafe impl<W: World> Send for Dma<W> {}
// SAFETY: `&Dma` only reads the pointer, the length and, by `new`'s contract, bytes no
// command is writing.
unsafe impl<W: World> Sync for Dma<W> {}

impl<W: World> Dma<W> {
    /// Allocates the buffer `spec` declares, zeroed.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a length of 0, with no call made. Otherwise the library's failure, which
    /// has no reason ([`CreateError`]): more than the env layer has, or an alignment past a
    /// cache line that is no power of two. The spec comes back in the error.
    ///
    /// # Safety
    ///
    /// The env layer was started in this process, in this world. From the moment a command
    /// is given this buffer until that command's callback has run, the buffer is the
    /// drive's: it is not dropped, and neither [`as_slice`](Self::as_slice) nor
    /// [`as_mut_slice`](Self::as_mut_slice) is called. A timeout callback is not the
    /// command's callback.
    #[track_caller]
    pub unsafe fn new<T>(lib: &Bound<W, T>, spec: DmaSpec) -> Result<Self, CreateError<DmaSpec>>
    where
        T: Binds<spdk_zmalloc> + Binds<spdk_free>,
    {
        let entry = spdk_zmalloc::ENTRY;
        if spec.len == 0 {
            return Err(CreateError {
                entry,
                spec,
                source: invalid(),
            });
        }
        // `SPDK_ENV_NUMA_ID_ANY` is -1; a node past `c_int` is no node.
        let node = spec.node.map_or(abi::SPDK_ENV_NUMA_ID_ANY, |node| {
            c_int::try_from(node).unwrap_or(c_int::MAX)
        });
        // SAFETY: the caller's contract; `unused` is null, as the library requires.
        let raw = unsafe {
            lib.spdk_zmalloc(
                spec.len,
                spec.align,
                core::ptr::null_mut(),
                node,
                abi::SPDK_MALLOC_DMA,
            )
        };
        let Some(raw) = NonNull::new(raw.cast::<u8>()) else {
            return Err(CreateError {
                entry,
                spec,
                source: unexplained(),
            });
        };
        Ok(Self {
            raw,
            len: spec.len,
            free: lib.only::<spdk_free>(),
            made_by: lib.world().os().getpid(),
        })
    }

    /// How many bytes.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Whether the buffer holds no byte: never, since an empty one is not allocated.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The bytes. Not while a command names the buffer ([`new`](Self::new)'s contract).
    #[must_use]
    pub const fn as_slice(&self) -> &[u8] {
        // SAFETY: the allocation is `len` bytes, initialised (zeroed, then written by this
        // program or by a drive), and by `new`'s contract nothing writes it now.
        unsafe { core::slice::from_raw_parts(self.raw.as_ptr(), self.len) }
    }

    /// The bytes, to write. Not while a command names the buffer ([`new`](Self::new)'s
    /// contract).
    #[must_use]
    pub const fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: as `as_slice`, and `&mut self` is the one borrow.
        unsafe { core::slice::from_raw_parts_mut(self.raw.as_ptr(), self.len) }
    }

    /// The buffer's start, never null, for a command's payload. Never pass it to `spdk_free`:
    /// drop the `Dma` instead.
    #[must_use]
    pub const fn as_mut_ptr(&mut self) -> *mut core::ffi::c_void {
        self.raw.as_ptr().cast()
    }

    /// Gives the buffer up without freeing it: its start and its length, for a program that
    /// frees it itself with `spdk_free`.
    #[must_use]
    pub fn into_raw(self) -> (*mut core::ffi::c_void, usize) {
        let this = ManuallyDrop::new(self);
        let parts = (this.raw.as_ptr().cast(), this.len);
        spent(this, |this| &this.free);
        parts
    }
}

impl<W: World> Drop for Dma<W> {
    fn drop(&mut self) {
        if self.free.world().os().getpid() != self.made_by {
            // The parent's buffer.
            return;
        }
        // SAFETY: the buffer came from the env layer, this value owns it, and by `new`'s
        // contract no command names it.
        unsafe { self.free.always().spdk_free(self.raw.as_ptr().cast()) };
    }
}

impl<W: World> fmt::Debug for Dma<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dma")
            .field("raw", &self.raw)
            .field("len", &self.len)
            .finish_non_exhaustive()
    }
}
