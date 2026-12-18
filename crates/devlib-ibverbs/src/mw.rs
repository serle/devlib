//! A memory window, owned and counted: [`Mw`], and the header's [`inc_rkey`].

use core::fmt;
use core::ptr::NonNull;
use std::io;

use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{Bound, alloc_mw, dealloc_mw};
use crate::device::Pd;
use crate::error::{CreateError, DestroyError, ended, forked};

/// The key a bind gives a window next: `rkey` with its low byte, the tag, one more (the
/// header's `ibv_inc_rkey`). The upper 24 bits are the window's index, which the device
/// chose.
///
/// The tag is the program's to count, per index: a key reused while a peer may still hold it
/// lets a stale request through. The device accepts a rebind with the key it had before.
#[must_use]
pub const fn inc_rkey(rkey: u32) -> u32 {
    (rkey & !0xff) | (rkey.wrapping_add(1) & 0xff)
}

/// The allocated window a [`Mw`] counts, with the count it holds of its domain.
struct Allocated<W: World> {
    raw: NonNull<abi::ibv_mw>,
    dealloc: Bound<W, One<dealloc_mw>>,
    pd: Pd<W>,
}

// SAFETY: the window is the kernel's object, named by a pointer the library allocated; any
// thread may name it in a request, and its free is made once, by the last count.
unsafe impl<W: World> Send for Allocated<W> {}
// SAFETY: `&Mw` reads only the pointer and the window's fixed fields.
unsafe impl<W: World> Sync for Allocated<W> {}

impl<W: World> Undo for Allocated<W> {
    const WHAT: &str = "ibv_mw";
    type World = W;
    fn world(&self) -> &W {
        self.dealloc.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the window is live and its last count is going; this process allocated it.
        let code = unsafe { self.dealloc.always().dealloc_mw(self.raw.as_ptr()) };
        Undone::by_code(code)
    }
}

/// A type 2 memory window, owned and counted: freed when its last count is dropped.
///
/// A window is a remote key apart from the registration: a `BIND_MW` work request on a queue
/// pair binds it to a range of an [`Mr`](crate::Mr) registered with `MW_BIND`, under the key
/// [`inc_rkey`] gives; a `LOCAL_INV` request, or a peer's `SEND_WITH_INV`, invalidates it.
/// A peer's request through an invalidated or freed window fails with `REM_ACCESS_ERR`.
///
/// - It holds a count of its [`Pd`]. `Clone` adds a count.
/// - The drop's call is told to the world and always made; if it fails, the window is
///   leaked. In a process that did not allocate it a drop calls nothing.
pub struct Mw<W: World> {
    counted: Counted<Allocated<W>>,
}

impl<W: World> Mw<W> {
    /// Allocates a type 2 window in `pd`, holding a count of it.
    ///
    /// # Errors
    ///
    /// The library's failure (`EOPNOTSUPP` from a provider without windows, `ENOMEM`); the
    /// domain comes back in the error.
    ///
    /// # Safety
    ///
    /// `ops` was read for the device `pd` is on.
    #[track_caller]
    pub unsafe fn new<'p, L>(
        ops: &Bound<W, L>,
        pd: &'p Pd<W>,
    ) -> Result<Self, CreateError<&'p Pd<W>>>
    where
        L: Binds<alloc_mw> + Binds<dealloc_mw>,
    {
        let Some(creator) = Creator::over(ops.world(), [pd.creator()]) else {
            return Err(CreateError {
                entry: alloc_mw::ENTRY,
                spec: pd,
                source: forked(),
            });
        };
        // SAFETY: the domain is live (`pd` holds a count) and of the table's device, by this
        // function's contract.
        let made = unsafe { ops.alloc_mw(pd.as_non_null().as_ptr(), abi::ibv_mw_type::TYPE_2) };
        let Some(raw) = NonNull::new(made) else {
            return Err(CreateError {
                entry: alloc_mw::ENTRY,
                spec: pd,
                source: io::Error::last_os_error(),
            });
        };
        Ok(Self {
            counted: Counted::with_creator(
                Allocated {
                    raw,
                    dealloc: ops.only::<dealloc_mw>(),
                    pd: pd.clone(),
                },
                creator,
            ),
        })
    }

    /// The window, for a bind or an invalidate request. Never pass it to `dealloc_mw` (drop
    /// the `Mw` instead) or to `ibv_bind_mw` (a type 1 call: this window is type 2).
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::ibv_mw {
        self.counted.raw.as_ptr()
    }

    /// The key the window was allocated with: the index a bind's key keeps, and the tag to
    /// count from.
    #[must_use]
    pub fn rkey(&self) -> u32 {
        // SAFETY: the window is live: this value holds a count of it. For a type 2 window
        // (the only kind `new` makes) a bind posted on a pair writes the key, which the poster
        // reads from its request; `ibv_bind_mw`, which writes this field, is a type 1 call
        // that `as_ptr` must never reach.
        unsafe { (*self.counted.raw.as_ptr()).rkey }
    }

    /// The domain the window is in.
    #[must_use]
    pub fn pd(&self) -> &Pd<W> {
        &self.counted.pd
    }

    /// How many counts of the window are held, this one included.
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

    /// Frees the window now.
    ///
    /// # Errors
    ///
    /// `EBUSY` while another count is held, and no call is made; `EPERM` in a process that did
    /// not allocate it; or the library's failure. The window comes back in the error, whole.
    #[track_caller]
    pub fn dealloc(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|window| {
                // SAFETY: the window is live and this is its last count; on success it is not
                // used again.
                let code = unsafe { window.dealloc.dealloc_mw(window.raw.as_ptr()) };
                if code == 0 {
                    Ok(())
                } else {
                    Err(io::Error::from_raw_os_error(code))
                }
            })
            .map_err(|(counted, why)| ended(dealloc_mw::ENTRY, Self { counted }, why))
    }
}

impl<W: World> Clone for Mw<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Mw<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mw")
            .field("raw", &self.counted.raw)
            .field("rkey", &self.rkey())
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::inc_rkey;

    #[test]
    fn the_tag_counts_in_the_low_byte_and_the_index_stays() {
        assert_eq!(inc_rkey(0x1234_5600), 0x1234_5601);
        assert_eq!(inc_rkey(0x1234_56ff), 0x1234_5600);
        assert_eq!(inc_rkey(0xffff_ffff), 0xffff_ff00);
    }
}
