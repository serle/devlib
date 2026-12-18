//! The catalogue vocabulary: what `catalogue!` writes per entry, what a table over catalogued
//! entries holds, and how such a table is resolved.
//!
//! An **entry** is one C function a family's catalogue lists. Its type says which library it is
//! in, the type of its function pointer, and the columns the core resolves it by. A table whose
//! fields are written `name: _` holds one [`One`] per entry, and the family's bound table calls
//! through them, each call a world call.

use core::ffi::c_void;
use core::fmt;
use core::ptr::NonNull;
use core::sync::atomic::AtomicBool;

use worldports::{World, WorldCell};

use crate::decl::{Declaration, Resolution, Source};
use crate::handle::ProcessWide;
use crate::table::{Entry, Table, resolve_into};
use crate::{Library, LoadError, Requirement, Version};

/// What the core knows of an entry: how its symbol is looked up.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Columns {
    /// The entry's name, as its type's.
    pub name: &'static str,
    /// The name the library is asked for: the entry's own, unless the catalogue gives `c_name`.
    pub symbol: &'static str,
    /// The symbol's version node, for a library that versions its symbols.
    pub node: Option<&'static str>,
    /// The version the entry appeared in, which a getter that takes a version is asked at.
    pub since: Option<Version>,
    /// Whether the library may lack the entry at any version: such an entry is only ever an
    /// `Option<_>` field.
    pub optional: bool,
    /// Whether the entry is a slot: a function pointer read from a handle the library
    /// returned, which no name finds. `symbol` is then the field that holds it.
    pub slot: bool,
    /// Whether the entry is asked of the library's per-device getter by `symbol`, for the handle
    /// a table is read for (Vulkan's device functions): found per handle, never once for the
    /// process.
    pub per_device: bool,
}

impl Columns {
    /// The columns of the entry `name`, looked up under its own name, with no node and no
    /// version.
    #[must_use]
    pub const fn named(name: &'static str) -> Self {
        Self {
            name,
            symbol: name,
            node: None,
            since: None,
            optional: false,
            slot: false,
            per_device: false,
        }
    }

    /// The name the library is asked for, where it is not the entry's own.
    #[must_use]
    pub const fn symbol(self, symbol: &'static str) -> Self {
        Self { symbol, ..self }
    }

    /// The symbol's version node.
    #[must_use]
    pub const fn node(self, node: &'static str) -> Self {
        Self {
            node: Some(node),
            ..self
        }
    }

    /// The version the entry appeared in.
    #[must_use]
    pub const fn since(self, since: Version) -> Self {
        Self {
            since: Some(since),
            ..self
        }
    }

    /// Marks an entry the library may lack at any version.
    #[must_use]
    pub const fn optional(self) -> Self {
        Self {
            optional: true,
            ..self
        }
    }

    /// Marks a slot: an entry read from a handle the library returned.
    #[must_use]
    pub const fn slot(self) -> Self {
        Self { slot: true, ..self }
    }

    /// Marks an entry asked of the library's per-device getter, for a handle.
    #[must_use]
    pub const fn per_device(self) -> Self {
        Self {
            per_device: true,
            ..self
        }
    }
}

/// An entry of a family's catalogue. `catalogue!` implements it, on an empty enum named as the
/// C function.
///
/// # Safety
///
/// `Raw` is the type of the function the library defines under `COLUMNS.symbol` (at
/// `COLUMNS.node`, or as its getter answers it at `COLUMNS.since`): a looked-up address is
/// called through it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an entry of a catalogue",
    note = "an entry is declared in its family's `devlib::catalogue!`"
)]
pub unsafe trait Catalogued: Sized + 'static {
    /// The library the entry is in.
    type Library: Library;
    /// The entry's function pointer.
    type Raw: Entry;
    /// How the entry is looked up.
    const COLUMNS: Columns;
}

/// One entry, resolved: what a table holds per field, and the table of one entry an owner
/// keeps for its drop. It hands its function pointer to the family's generated code only.
pub struct One<E: Catalogued>(E::Raw);

impl<E: Catalogued> Clone for One<E> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<E: Catalogued> Copy for One<E> {}

impl<E: Catalogued> fmt::Debug for One<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("One").field(&E::COLUMNS.name).finish()
    }
}

impl<E: Catalogued> One<E> {
    /// The entry at `addr`.
    ///
    /// # Safety
    ///
    /// `addr` is the address the entry's library answered for the entry.
    #[doc(hidden)]
    #[must_use]
    pub unsafe fn __from_addr(addr: NonNull<c_void>) -> Self {
        // SAFETY: the caller's contract, and `Catalogued`'s: the function at `addr` has the
        // type `E::Raw`.
        Self(unsafe { E::Raw::from_addr(addr) })
    }

    /// The entry whose function pointer is `raw`.
    ///
    /// # Safety
    ///
    /// `raw` is the entry's pointer, as a table of the entry's library handed it out.
    #[doc(hidden)]
    #[inline(always)]
    #[must_use]
    pub unsafe fn __new(raw: E::Raw) -> Self {
        Self(raw)
    }

    /// The function pointer, for the generated method that calls it through the world.
    #[doc(hidden)]
    #[inline(always)]
    #[must_use]
    pub fn __raw(&self) -> E::Raw {
        self.0
    }
}

/// A table that has entry `E`.
///
/// # Safety
///
/// The pointer handed out is the entry's, resolved against the library of the world the table
/// is bound in. `#[devlib::table]` writes the impls.
#[diagnostic::on_unimplemented(
    message = "the table `{Self}` does not declare `{E}`",
    label = "add the field to the `#[devlib::table]`; if it is there as `Option<_>`, ask with `offered::<{E}>()`"
)]
pub unsafe trait Binds<E: Catalogued> {
    /// The entry's function pointer.
    #[doc(hidden)]
    fn __entry(&self) -> E::Raw;
}

/// A table that has entry `E`, or has it as `Option<_>`.
///
/// # Safety
///
/// As [`Binds`].
#[diagnostic::on_unimplemented(
    message = "the table `{Self}` does not declare `{E}`",
    label = "add the field to the `#[devlib::table]`, as `{E}: _` or `{E}: Option<_>`"
)]
pub unsafe trait MayBind<E: Catalogued> {
    /// The entry's function pointer, or `None` when the library lacks it.
    #[doc(hidden)]
    fn __offered(&self) -> Option<E::Raw>;
}

// SAFETY: the one entry is the table.
unsafe impl<E: Catalogued> Binds<E> for One<E> {
    #[inline(always)]
    fn __entry(&self) -> E::Raw {
        self.0
    }
}

// SAFETY: as above.
unsafe impl<E: Catalogued> MayBind<E> for One<E> {
    #[inline(always)]
    fn __offered(&self) -> Option<E::Raw> {
        Some(self.0)
    }
}

// SAFETY: the table behind the reference answers.
unsafe impl<E: Catalogued, T: Binds<E>> Binds<E> for &T {
    #[inline(always)]
    fn __entry(&self) -> E::Raw {
        T::__entry(self)
    }
}

// SAFETY: as above.
unsafe impl<E: Catalogued, T: MayBind<E>> MayBind<E> for &T {
    #[inline(always)]
    fn __offered(&self) -> Option<E::Raw> {
        T::__offered(self)
    }
}

/// A library that has a catalogue: `catalogue!` implements it once per library, and says which
/// type is the library's bound table.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "the library `{Self}` has no catalogue",
    note = "a table whose fields are written `name: _` names entries of its library's `devlib::catalogue!`"
)]
pub trait Indexed: Library {
    /// The family's bound table: a table together with the world it was resolved in.
    type Bound<W: World, T>;

    /// Binds `table` to `world`.
    fn bound<W: World, T>(world: W, table: T) -> Self::Bound<W, T>;
}

/// The bound table of `T`'s library, over `Held`: what `T::resolve` answers.
#[doc(hidden)]
pub type BoundOf<W, T, Held> = <<T as Table>::Library as Indexed>::Bound<W, Held>;

/// Binds a resolved table to the world it was resolved in.
#[doc(hidden)]
pub fn bound<T: Table<Library: Indexed>, W: World, Held>(
    w: &W,
    table: Held,
) -> BoundOf<W, T, Held> {
    <T::Library as Indexed>::bound(w.clone(), table)
}

/// One field of a catalogued table: the entry's columns, and whether the field is required.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct Wanted {
    columns: Columns,
    required: bool,
}

/// What a table's field asks for: entry `E` of the table's own library, required or not.
///
/// # Panics
///
/// At build time, when a required field names an entry its library may lack at any version,
/// or the entry's columns do not suit how its library resolves.
#[doc(hidden)]
#[must_use]
pub const fn wanted<T, E>(required: bool) -> Wanted
where
    T: Table,
    E: Catalogued<Library = T::Library> + ProcessWide,
{
    Wanted::of::<T, E>(required)
}

impl Wanted {
    /// What a field of `T` asks for: entry `E`, required or not.
    pub(crate) const fn of<T, E>(required: bool) -> Self
    where
        T: Table,
        E: Catalogued<Library = T::Library>,
    {
        let columns = E::COLUMNS;
        assert!(
            !(required && columns.optional),
            "the library may lack this entry at any version: write the field as `Option<_>`"
        );
        check_columns(crate::table::decl::<T>(), &columns);
        Self { columns, required }
    }

    /// The entry's columns.
    pub(crate) const fn columns(&self) -> &Columns {
        &self.columns
    }

    /// Whether the field is required.
    pub(crate) const fn required(&self) -> bool {
        self.required
    }
}

/// A field written bare (`name: _`) names an entry no newer than its table's floor: the
/// entry's node or its `since` is at or below `at`, the table's highest row (`table_version`).
/// A table with no row of the library's shape has the floor every binding has, the oldest node
/// the library lists: it covers that node and any older one an entry names.
///
/// # Panics
///
/// At build time, with the message the table's author reads.
#[doc(hidden)]
pub const fn check_floor<T, E>(at: Option<Version>)
where
    T: Table,
    E: Catalogued<Library = T::Library>,
{
    const NEWER: &str = "this entry is newer than the table's floor, so a library that meets the floor may lack it: \
         raise a row of `requires(..)` to the entry's node or version, or write the field as `Option<_>`";
    let (d, columns) = (crate::table::decl::<T>(), E::COLUMNS);
    if let Some(node) = columns.node {
        let covered = match (at, d.version) {
            (Some(at), _) => at.covers_node(node, d.nodes_by_release),
            (None, Source::Node { nodes, .. }) => {
                !nodes.is_empty() && Version::node(nodes[0].node).meets(Version::node(node))
            }
            (None, _) => false,
        };
        assert!(covered, "{}", NEWER);
    }
    if let Some(since) = columns.since {
        let covered = match at {
            Some(at) => at.meets(since),
            None => false,
        };
        assert!(covered, "{}", NEWER);
    }
}

/// An entry's columns suit how its library resolves: a node for a library that versions its
/// symbols and for no other, a `since` for a getter that takes a version and for no other.
///
/// # Panics
///
/// At build time, with the message the catalogue's author reads.
#[doc(hidden)]
pub const fn check_columns(d: &Declaration, columns: &Columns) {
    if columns.per_device {
        assert!(
            d.per_device.is_some(),
            "a slot asked of the per-device getter needs `resolve_per_device` in the library's declaration"
        );
        assert!(
            columns.node.is_none() && columns.since.is_none() && !columns.optional,
            "a slot is asked of the per-device getter: it has no `node`, no `since` and no `optional`"
        );
        return;
    }
    if columns.slot {
        assert!(
            columns.node.is_none() && columns.since.is_none() && !columns.optional,
            "a slot is read from its handle: it has no `node`, no `since` and no `optional`"
        );
        return;
    }
    match d.resolve {
        None => panic!("a report-only library resolves nothing: it has no catalogue"),
        Some(Resolution::Dlvsym) => assert!(
            columns.node.is_some() && columns.since.is_none(),
            "a library that versions its symbols gives each entry a `node`, and no `since`"
        ),
        Some(Resolution::Dlsym) => assert!(
            columns.node.is_none() && columns.since.is_none(),
            "a library resolved by name gives its entries `node: unversioned`, and no `since`"
        ),
        Some(Resolution::Getter { takes_version, .. }) => assert!(
            columns.node.is_none() && columns.since.is_some() == takes_version,
            "an entry asked of a getter has no `node`, and a `since` exactly when the getter takes a version"
        ),
    }
}

/// The catalogue of `L` names the family `library!` gave it, and the file its entries are in
/// is one of the library's.
///
/// # Panics
///
/// At build time, with the message the catalogue's author reads.
#[doc(hidden)]
pub const fn check_catalogue<L: Library>(family: &str, files: &[&str]) {
    assert!(
        crate::decl::str_eq(L::FAMILY, family),
        "`family` is not the name the library's `library!` gives its entries"
    );
    let mut i = 0;
    while i < files.len() {
        let mut found = false;
        let mut j = 0;
        while j < L::DECL.sonames.len() {
            found |= crate::decl::bytes_eq(L::DECL.sonames[j].name.to_bytes(), files[i].as_bytes());
            j += 1;
        }
        assert!(
            found,
            "a `file` or `from` is not one of the library's sonames"
        );
        i += 1;
    }
}

/// Resolves a catalogued table's entries against its library's one binding: every required
/// entry or none, and each optional one where the library has it.
///
/// `Ok` holds one address per field, in `fields`' order: `Some` for every required field.
///
/// # Errors
///
/// The binding's refusal; `DriverTooOld` for an own row the bound version does not meet;
/// `NotOffered` naming the first required entry the library lacks; `Mismatch` for an entry from
/// an object the library is not; `CallFailed` when the getter's own call fails.
#[doc(hidden)]
pub fn resolve_catalogued<T: Table, W: World, const N: usize>(
    w: &W,
    rows: &'static [Requirement],
    fields: &[Wanted; N],
    resolved: &'static WorldCell<AtomicBool>,
) -> Result<[Option<NonNull<c_void>>; N], LoadError> {
    let mut addrs = [None; N];
    let since = fields.map(|f| f.columns.since);
    let nodes = fields.map(|f| f.columns.node);
    let entries: [(&'static str, &[&'static str]); N] =
        core::array::from_fn(|i| (fields[i].columns.symbol, nodes[i].as_slice()));
    let required = fields.map(|f| f.required);
    // SAFETY: no device: the entries resolve against the binding.
    unsafe {
        resolve_into::<T::Library, W>(w, None, rows, &since, &entries, &required, &mut addrs)
    }?;
    crate::rows::set_resolved(w, resolved);
    Ok(addrs)
}

/// The refusal for a required entry the library lacks: what a table's expansion answers if a
/// required field ever came back empty.
#[doc(hidden)]
#[must_use]
pub const fn not_offered<T: Table, E: Catalogued>() -> LoadError {
    LoadError::NotOffered {
        library: crate::table::library_name::<T>(),
        symbol: Some(E::COLUMNS.symbol),
    }
}

#[cfg(test)]
mod tests {
    use super::Columns;
    use crate::Version;

    #[test]
    fn columns_start_from_the_name_and_take_what_is_given() {
        let plain = Columns::named("ibv_alloc_pd");
        assert_eq!(
            (plain.name, plain.symbol, plain.node, plain.optional),
            ("ibv_alloc_pd", "ibv_alloc_pd", None, false)
        );
        let full = Columns::named("cuMemPrefetchAsync_v2")
            .symbol("cuMemPrefetchAsync")
            .since(Version::number(12020))
            .optional();
        assert_eq!(
            (full.name, full.symbol, full.since, full.optional),
            (
                "cuMemPrefetchAsync_v2",
                "cuMemPrefetchAsync",
                Some(Version::number(12020)),
                true
            )
        );
        assert_eq!(
            Columns::named("ibv_reg_mr").node("IBVERBS_1.1").node,
            Some("IBVERBS_1.1")
        );
    }
}
