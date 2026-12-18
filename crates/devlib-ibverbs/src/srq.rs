//! A shared receive queue, owned and counted: [`Srq`], declared by an [`SrqSpec`].
//!
//! Several queue pairs can take their receives from one shared queue, posted with
//! `post_srq_recv`. A pair's destroy is no word for the receives on a shared queue: they stay
//! posted until the shared queue hands each back in a completion, or the queue is destroyed.

use core::ffi::c_void;
use core::fmt;
use core::ptr::NonNull;
use std::io;

use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{Bound, ibv_create_srq, ibv_destroy_srq};
use crate::device::Pd;
use crate::error::{CreateError, DestroyError, ended, forked};

/// What a shared receive queue is created with.
pub struct SrqSpec<'a, W: World> {
    /// The protection domain.
    pub pd: &'a Pd<W>,
    /// The fewest receive requests outstanding and pieces per request; the library may grant
    /// more. Its `srq_limit` is the count below which the queue reports an event, 0 for none.
    pub attr: abi::ibv_srq_attr,
    /// A word of the caller's, kept in the queue.
    pub srq_context: *mut c_void,
}

impl<W: World> Clone for SrqSpec<'_, W> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<W: World> Copy for SrqSpec<'_, W> {}

impl<W: World> fmt::Debug for SrqSpec<'_, W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SrqSpec")
            .field("pd", &self.pd)
            .field("max_wr", &self.attr.max_wr)
            .finish_non_exhaustive()
    }
}

/// The queue an [`Srq`] counts, with the count it holds of its domain.
struct Created<W: World> {
    raw: NonNull<abi::ibv_srq>,
    lib: Bound<W, One<ibv_destroy_srq>>,
    attr: abi::ibv_srq_attr,
    pd: Pd<W>,
}

// SAFETY: the library's objects may be used from any thread; `Created` is reached only through
// its `Counted`, which shares it read-only and undoes it once.
unsafe impl<W: World> Send for Created<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Created<W> {}

impl<W: World> Undo for Created<W> {
    const WHAT: &str = "ibv_srq";
    type World = W;
    fn world(&self) -> &W {
        self.lib.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the queue is live and its last count is going: no pair names it.
        let code = unsafe { self.lib.always().ibv_destroy_srq(self.raw.as_ptr()) };
        Undone::by_code(code)
    }
}

/// A shared receive queue, owned and counted: destroyed when its last count is dropped.
///
/// - `Clone` adds a count; a [`Qp`](crate::Qp) that takes from it holds one, and it holds one
///   of its [`Pd`].
/// - Destroying it drops the receives still posted, with no completion: memory they name may
///   be released only afterwards.
/// - The drop's call is told to the world and always made; if it fails, the queue is leaked.
///   In a process that did not create it a drop calls nothing.
pub struct Srq<W: World> {
    counted: Counted<Created<W>>,
}

impl<W: World> Srq<W> {
    /// Creates a shared receive queue in `spec.pd`.
    ///
    /// # Errors
    ///
    /// The library's failure, with the spec back.
    #[track_caller]
    pub fn new<'a, T>(
        lib: &Bound<W, T>,
        spec: SrqSpec<'a, W>,
    ) -> Result<Self, CreateError<SrqSpec<'a, W>>>
    where
        T: Binds<ibv_create_srq> + Binds<ibv_destroy_srq>,
    {
        let Some(creator) = Creator::over(lib.world(), [spec.pd.creator()]) else {
            return Err(CreateError {
                entry: ibv_create_srq::ENTRY,
                spec,
                source: forked(),
            });
        };
        let mut init = abi::ibv_srq_init_attr {
            srq_context: spec.srq_context,
            attr: spec.attr,
        };
        // SAFETY: the domain is live (the spec borrows a count of it); `init` is valid for
        // reads and writes during the call.
        let made = unsafe { lib.ibv_create_srq(spec.pd.as_non_null().as_ptr(), &raw mut init) };
        let Some(raw) = NonNull::new(made) else {
            return Err(CreateError {
                entry: ibv_create_srq::ENTRY,
                spec,
                source: io::Error::last_os_error(),
            });
        };
        Ok(Self {
            counted: Counted::with_creator(
                Created {
                    raw,
                    lib: lib.only::<ibv_destroy_srq>(),
                    attr: init.attr,
                    pd: spec.pd.clone(),
                },
                creator,
            ),
        })
    }

    /// Destroys the queue now.
    ///
    /// # Errors
    ///
    /// `EBUSY` while another count is held, and no call is made; `EPERM` in a process that did
    /// not create it; or the library's failure. The queue comes back in the error.
    #[track_caller]
    pub fn destroy(self) -> Result<(), DestroyError<Self>> {
        let entry = ibv_destroy_srq::ENTRY;
        self.counted
            .end(|queue| {
                // SAFETY: the queue is live and this is its last count; on success it is not
                // used again.
                let code = unsafe { queue.lib.ibv_destroy_srq(queue.raw.as_ptr()) };
                if code == 0 {
                    Ok(())
                } else {
                    Err(io::Error::from_raw_os_error(code))
                }
            })
            .map_err(|(counted, why)| ended(entry, Self { counted }, why))
    }

    /// The raw `ibv_srq`, never null, for `post_srq_recv` and the calls not wrapped here.
    /// Never pass it to `ibv_destroy_srq`: drop the queue instead.
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::ibv_srq {
        self.counted.raw.as_ptr()
    }

    /// The domain it was created in.
    #[must_use]
    pub fn pd(&self) -> &Pd<W> {
        &self.counted.pd
    }

    /// What the library granted at creation: at least what was asked for.
    #[must_use]
    pub fn attr(&self) -> abi::ibv_srq_attr {
        self.counted.attr
    }

    /// How many counts of the queue are held, this one included.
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

impl<W: World> Clone for Srq<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Srq<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Srq")
            .field("raw", &self.counted.raw)
            .field("max_wr", &self.counted.attr.max_wr)
            .field("counts", &self.counted.counts())
            .finish_non_exhaustive()
    }
}
