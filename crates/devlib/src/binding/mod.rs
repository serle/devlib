//! The binding: a library bound once per world (on `Host`, once per process), the sealed
//! `Library` trait, and the one version check against the union's floor.

use core::ffi::{CStr, c_void};
use core::marker::PhantomData;
use core::ptr::NonNull;
use core::sync::atomic::{AtomicBool, Ordering};

use worldports::{Issuer, Loader, Timestamp, World, WorldCell};

use crate::decl::Declaration;
use crate::dl::{self, Handle, Object};
use crate::{LoadError, Requirement, Version, rows};

mod bind;

pub(crate) use bind::{SetFailure, highest, why_not_opened, why_set_not_opened};
use bind::{bind_now, reading, too_old};
pub(crate) use bind::{meets, named};

pub(crate) mod sealed {
    use core::ffi::{CStr, c_void};
    use core::ptr::NonNull;

    use worldports::World;

    use super::BindingCell;
    use crate::decl::Declaration;
    use crate::{LoadError, Version};

    /// Only `library!` implements it, and it holds what `library!` writes, so a crate that
    /// tries `impl devlib::Library` by hand meets this bound first and alone.
    #[diagnostic::on_unimplemented(
        message = "`{Self}` is not a library devlib declares",
        label = "not a devlib library",
        note = "a library is declared by its family's crate, with `devlib::library!`; nothing implements `devlib::Library` by hand"
    )]
    pub trait Sealed: Sized + 'static {
        #[doc(hidden)]
        const DECL: &'static Declaration;
        /// The library's name in its calls' entries (`ibverbs`, of `ibverbs.ibv_alloc_pd`).
        #[doc(hidden)]
        const FAMILY: &'static str;
        /// The library's one cell, read through `World::cached`, so each world keeps its own.
        #[doc(hidden)]
        const CELL: &'static BindingCell;

        /// Reads one of the library's version sources, each of its functions told to `w` as the
        /// entry `library!` wrote for it: `which` is 0 for the declaration's own source, and
        /// `i` for soname `i`'s own version function.
        ///
        /// # Errors
        ///
        /// What the source's reader answers, without the library's name.
        ///
        /// # Safety
        ///
        /// `addrs` are the looked-up definitions of that source's functions, in its order.
        #[doc(hidden)]
        unsafe fn read_version<W: World>(
            w: &W,
            which: usize,
            addrs: &[NonNull<c_void>],
        ) -> Result<Version, LoadError>;

        /// Asks the library's getter, or its per-device getter, for `name` at `at`, told to `w`
        /// as the entry `library!` wrote for it: `None` when the library has no such entry.
        ///
        /// # Errors
        ///
        /// What the getter's row's `ask` answers, without the library's name.
        ///
        /// # Safety
        ///
        /// `getter` is the looked-up definition of the getter the declaration names for that
        /// kind of table, and `device` is null or a live device it accepts.
        #[doc(hidden)]
        unsafe fn ask<W: World>(
            w: &W,
            per_device: bool,
            getter: NonNull<c_void>,
            device: *mut c_void,
            name: &CStr,
            at: Version,
        ) -> Result<Option<NonNull<c_void>>, LoadError>;
    }
}

/// A library declared with `library!`: a table's `library` names one. Only `library!` implements
/// it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a library devlib declares",
    label = "not a devlib library",
    note = "a table's `library = …` names a library type a family's crate declares (`devlib_cuda::Cuda`, `devlib_ibverbs::Ibverbs`, …)"
)]
pub trait Library: sealed::Sealed + Sized + 'static {}

/// Where the bound copy came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The copy the process already held, linked dynamically or statically, which no open of
    /// devlib's loaded.
    InProcess,
    /// Loaded by an open of devlib's own, in this process: at this bind, or earlier, for
    /// another declaration, through another world, or as a member of another library's set.
    Opened,
}

/// A library's cell: its binding, or its refusal, kept per world (`World::cached`) beside the
/// issuer of the loader that made it.
#[doc(hidden)]
pub type BindingCell = WorldCell<Issued<Bound>>;

/// A loader-derived value as a world's cache keeps it: the issuer of the loader that made it,
/// outside the `Result`, so a refusal is checked as a value is.
#[doc(hidden)]
pub type Issued<T> = (Issuer, Result<T, LoadError>);

/// The issuer of `w`'s loader: the one place devlib asks, so every cached read compares against
/// the same answer.
fn issuer_of<W: World>(w: &W) -> Issuer {
    // Cheap by `Loader::issuer`'s contract: no call to the linker (on `Host`, one load).
    w.loader().issuer()
}

/// Makes a loader-derived value for `w`'s cache, stamped with `w`'s loader.
#[doc(hidden)]
pub fn issued<T, W: World>(w: &W, make: impl FnOnce() -> Result<T, LoadError>) -> Issued<T> {
    let issuer = issuer_of(w);
    (issuer, make())
}

/// Reads what `w`'s cache answered for `what`, after checking that `w`'s loader made it.
///
/// Every read takes this path: a hit, a miss, a refusal. A world whose cache is shared with
/// another (the process's, say) while its loader differs breaches `World::cached`'s contract,
/// and would hand one world another's handles or refusal; the check refuses it.
///
/// # Errors
///
/// The refusal the value holds; `NotYet` when the cache answered nothing, since another thread
/// is making the value; `OtherLoader` when another world's loader made it.
#[doc(hidden)]
pub fn checked<'a, T, W: World>(
    w: &W,
    kept: Option<&'a Issued<T>>,
    what: &'static str,
) -> Result<&'a T, LoadError> {
    let Some((issuer, kept)) = kept else {
        return Err(LoadError::NotYet { library: what });
    };
    if *issuer != issuer_of(w) {
        return Err(LoadError::OtherLoader { library: what });
    }
    kept.as_ref().map_err(|e| *e)
}

/// A bound library with its type erased: what a library's cell holds, so the binding's own
/// code is written once and not once per library. [`Binding<L>`] is this, typed.
#[doc(hidden)]
#[derive(Debug)]
pub struct Bound {
    decl: &'static Declaration,
    /// One per soname, in the declaration's order; the main program's handle for a static copy.
    handles: Box<[Handle]>,
    /// The object each soname is, by the loader's identity: the executable's for a static copy.
    objects: Box<[Object]>,
    version: Version,
    /// The second reading, a release, for a declaration that names one (libibverbs): the
    /// refusal its reader gave, if it read nothing, which only release rows meet.
    release: Option<Result<Version, LoadError>>,
    /// The optional members of the library's set that were found nowhere and left out, when
    /// devlib opened the set.
    left_out: Box<[&'static CStr]>,
    origin: Origin,
    floor: Option<&'static Requirement>,
    /// Set when a table met a row the fold had not seen.
    rows_incomplete: AtomicBool,
}

/// The bound library: what `open` returns, shared by every consumer in one world.
#[derive(Debug)]
#[repr(transparent)]
pub struct Binding<L> {
    bound: Bound,
    library: PhantomData<fn() -> L>,
}

impl<L: Library> Binding<L> {
    /// The version found.
    #[must_use]
    pub fn version(&self) -> Version {
        self.bound.version
    }

    /// Where the bound copy came from.
    #[must_use]
    pub fn origin(&self) -> Origin {
        self.bound.origin
    }

    /// The row that sets the floor of the version's shape; `None` when no row names the library.
    #[must_use]
    pub fn floor(&self) -> Option<&'static Requirement> {
        self.bound.floor
    }

    /// `bound`, typed as `L`'s.
    fn typed(bound: &'static Bound) -> &'static Self {
        // By name: a `const`'s address is not unique, so two uses of `L::DECL` may differ.
        debug_assert_eq!(
            bound.decl.name,
            L::DECL.name,
            "a binding of another library"
        );
        // SAFETY: `Binding<L>` is `repr(transparent)` over `Bound` (its other field is a
        // zero-sized `PhantomData`), so the two references have one layout and one validity;
        // `bound` is `L`'s, read from `L::CELL`.
        unsafe { &*core::ptr::from_ref(bound).cast::<Self>() }
    }
}

impl Bound {
    /// The version found.
    pub(crate) fn version(&self) -> Version {
        self.version
    }

    /// Where the bound copy came from.
    pub(crate) fn origin(&self) -> Origin {
        self.origin
    }

    /// The reading a row is compared against: the version, or the release for a release row
    /// of a declaration that reads one beside its nodes.
    ///
    /// # Errors
    ///
    /// The release reader's refusal, for a release row when the reader read nothing.
    pub(crate) fn found_for(&self, required: Version) -> Result<Version, LoadError> {
        reading(self.version, self.release, required)
    }

    /// The release read beside the nodes, for a declaration that reads one: the unread version
    /// when its reader read nothing.
    pub(crate) fn release(&self) -> Option<Version> {
        self.release.map(|r| r.unwrap_or(Version::unknown()))
    }

    /// The optional members of the library's set left out when devlib opened it.
    pub(crate) fn left_out(&self) -> &[&'static CStr] {
        &self.left_out
    }

    /// Whether a table met a row the fold had not seen: the report's, per library.
    pub(crate) fn rows_incomplete(&self) -> bool {
        self.rows_incomplete.load(Ordering::Relaxed)
    }

    /// The bound handles, one per soname.
    pub(crate) fn handles(&self) -> &[Handle] {
        &self.handles
    }

    /// Whether `addr` lies in one of the bound objects, asked of the loader
    /// that bound them.
    pub(crate) fn owns(&self, l: &impl Loader, addr: NonNull<c_void>) -> bool {
        dl::object_at(l, addr).is_some_and(|o| self.objects.contains(&o))
    }

    /// A table's own rows against the bound version, as a guard: a row the
    /// fold counted passes by construction; one it did not see is refused if unmet, and marks the
    /// union incomplete either way.
    ///
    /// # Errors
    ///
    /// `DriverTooOld` naming the first row the bound version does not meet.
    pub(crate) fn guard(&self, own: &'static [Requirement]) -> Result<(), LoadError> {
        for row in own {
            if !rows::in_union(row) {
                self.rows_incomplete.store(true, Ordering::Relaxed);
            }
            let found = self.found_for(row.required)?;
            if !meets(self.decl, found, row.required) {
                return Err(too_old(self.decl, row, found));
            }
        }
        Ok(())
    }
}

/// Binds `L`, once per world: the first call in `w` binds, and every call in `w` returns that
/// binding or that refusal. Each call devlib makes into the library while it
/// opens is told to `w`. It never waits: while another thread of `w` binds the library, the
/// answer is `NotYet`.
pub(crate) fn bind<L: Library, W: World>(w: &W) -> Result<&'static Bound, LoadError> {
    checked(
        w,
        w.cached(L::CELL, || issued(w, || bind_now::<L, W>(w))),
        L::DECL.name,
    )
}

/// [`bind`], waiting until `deadline` on `w`'s clock while another thread of `w` binds the
/// library; `NotYet` once it passes.
pub(crate) fn bind_by<L: Library, W: World>(
    w: &W,
    deadline: Timestamp,
) -> Result<&'static Bound, LoadError> {
    checked(
        w,
        w.cached_by(L::CELL, deadline, || issued(w, || bind_now::<L, W>(w))),
        L::DECL.name,
    )
}

/// [`bind`] for a caller that must have an answer to keep, a table filling its own cell: it
/// never answers `NotYet`. While another thread of `w` binds the library, this one binds it as
/// well and the world keeps whichever value is published first; the other is dropped, its
/// library left open.
pub(crate) fn bind_or_join<L: Library, W: World>(w: &W) -> Result<&'static Bound, LoadError> {
    let bind = || issued(w, || bind_now::<L, W>(w));
    let kept = match w.cached(L::CELL, bind) {
        Some(kept) => kept,
        None => w.install(L::CELL, bind()),
    };
    checked(w, Some(kept), L::DECL.name)
}

/// Binds `L` once per world.
#[doc(hidden)]
pub fn open<L: Library, W: World>(w: &W) -> Result<&'static Binding<L>, LoadError> {
    bind::<L, W>(w).map(Binding::typed)
}

/// Binds `L` once per world, waiting until `deadline` for another thread's bind.
#[doc(hidden)]
pub fn open_by<L: Library, W: World>(
    w: &W,
    deadline: Timestamp,
) -> Result<&'static Binding<L>, LoadError> {
    bind_by::<L, W>(w, deadline).map(Binding::typed)
}
