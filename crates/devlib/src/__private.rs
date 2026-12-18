//! What the `#[devlib::table]` expansion reaches: the declaration vocabulary and the checks; and,
//! under the test-only `fixtures`, devlib's own test seams. Not surface.

pub use crate::binding::sealed::Sealed;
pub use crate::binding::{BindingCell, Issued, checked, issued, open, open_by};
pub use crate::catalogue::{
    BoundOf, Indexed, Wanted, bound, check_catalogue, check_columns, check_floor, not_offered,
    resolve_catalogued, wanted,
};
pub use crate::data::check_thread_local;
pub use crate::decl::{
    Comparison, Declaration, FileName, Node, Resolution, Soname, Source, check_declaration,
    check_entry, check_getter_version, check_row, check_since, check_table, name, read,
    table_version,
};
pub use crate::fails::check_bare_code;
pub use crate::handle::{
    DeviceWord, Found, ProcessWide, ReadFor, asked_of_getter, found, process_wide, through_getter,
    wanted_for,
};
pub use crate::rows::TableRecord;
pub use crate::table::{Entry, Table, decl, library_name, resolve};
pub use worldports;
pub use worldports::{Timestamp, World, WorldCell};

/// `L`'s declaration.
#[cfg(feature = "fixtures")]
#[must_use]
pub const fn declaration<L: crate::Library>() -> &'static Declaration {
    L::DECL
}

/// The union for `L`: every row of every crate linked in that names it.
#[cfg(feature = "fixtures")]
#[must_use]
pub fn union<L: crate::Library>() -> Vec<crate::Requirement> {
    crate::rows::union_of(L::DECL.name).copied().collect()
}

/// The consumers of `L` whose tables have resolved so far in `w`.
#[cfg(feature = "fixtures")]
#[must_use]
pub fn resolved<L: crate::Library>(w: &impl World) -> Vec<&'static str> {
    crate::rows::resolved_consumers(w, L::DECL.name).collect()
}

/// Whether a table over `L` met a row the fold had not seen in `w`;
/// `false` while `L` is unbound or refused.
#[cfg(feature = "fixtures")]
#[must_use]
pub fn rows_incomplete<L: crate::Library>(w: &impl World) -> bool {
    let soon = fixtures::harness::soon(w);
    crate::binding::bind_by::<L, _>(w, soon).is_ok_and(crate::binding::Bound::rows_incomplete)
}

/// The test-only declarations over the C fixture libraries.
#[cfg(feature = "fixtures")]
pub mod fixtures {
    pub use crate::fixtures::*;
}
