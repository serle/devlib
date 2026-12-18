//! Requirement rows and the link sections the union is read from.
//!
//! Every row of every crate linked in sits in the section `devlib_rows`, which the linker bounds
//! with `__start_devlib_rows` and `__stop_devlib_rows`; devlib reads the rows between them. The
//! union is fixed at link time, so the first bind sees every row.

use core::sync::atomic::{AtomicBool, Ordering};

use worldports::{World, WorldCell};

use crate::Version;

/// A requirement row: the version of one library that one capability of one consumer needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Requirement {
    /// The declaration's name (`"Cuda"`).
    pub library: &'static str,
    /// What the consumer does with the library (`"cuda:managed-location"`).
    pub capability: &'static str,
    /// The consumer (`"devlib"` for a declaration's own row).
    pub consumer: &'static str,
    /// The version the capability requires.
    pub required: Version,
}

/// A table's record: its consumer and whether it has resolved.
#[doc(hidden)]
#[derive(Debug)]
pub struct TableRecord {
    /// The library's declaration name.
    pub library: &'static str,
    /// The table's consumer.
    pub consumer: &'static str,
    /// Set once the table has resolved, per world (`World::install`).
    pub resolved: &'static WorldCell<AtomicBool>,
}

/// A table's flag in `w`, unset until the table resolves there.
pub(crate) fn resolved_flag<W: World>(
    w: &W,
    resolved: &'static WorldCell<AtomicBool>,
) -> &'static AtomicBool {
    // `install` always answers: an unset flag loses to the one already there.
    w.install(resolved, AtomicBool::new(false))
}

/// Records that the table whose flag is `resolved` has resolved in `w`.
pub(crate) fn set_resolved<W: World>(w: &W, resolved: &'static WorldCell<AtomicBool>) {
    resolved_flag(w, resolved).store(true, Ordering::Release);
}

static NO_FLAG: WorldCell<AtomicBool> = WorldCell::new();

// One anchor per section: with no entry at all, `__start_`/`__stop_` are undefined and the link
// fails (bfd and lld). An anchor's
// empty `library` keeps it out of every union.
#[used]
#[unsafe(link_section = "devlib_rows")]
static ANCHOR_ROW: Requirement = Requirement {
    library: "",
    capability: "",
    consumer: "devlib",
    required: Version::number(0),
};
#[used]
#[unsafe(link_section = "devlib_tables")]
static ANCHOR_TABLE: TableRecord = TableRecord {
    library: "",
    consumer: "devlib",
    resolved: &NO_FLAG,
};

// Miri lays out no link section: under it the bounds are not declared, and every section reads
// as empty, so a test that needs a row is ignored there.
#[cfg(not(miri))]
#[expect(
    improper_ctypes,
    reason = "only the addresses are taken: the linker's section bounds"
)]
unsafe extern "C" {
    static __start_devlib_rows: Requirement;
    static __stop_devlib_rows: Requirement;
    static __start_devlib_tables: TableRecord;
    static __stop_devlib_tables: TableRecord;
}

/// The entries between a section's `__start_` and `__stop_` symbols.
///
/// # Safety
///
/// `start..stop` bound one link section that holds only `T`s, each placed by a `#[used]` static
/// of type `T` or `[T; N]`, so the linker laid them end to end at `T`'s alignment.
#[cfg_attr(
    all(miri, not(test)),
    expect(dead_code, reason = "Miri reads every section as empty")
)]
unsafe fn section<T>(start: *const T, stop: *const T) -> &'static [T] {
    let bytes = stop.addr() - start.addr();
    debug_assert_eq!(bytes % size_of::<T>(), 0, "a section of whole entries");
    // SAFETY: the caller's contract: `bytes / size_of::<T>()` `T`s, laid out by the linker from
    // immutable statics, alive for the process.
    unsafe { core::slice::from_raw_parts(start, bytes / size_of::<T>()) }
}

/// Every row in the section, devlib's anchor included.
#[cfg(not(miri))]
fn section_rows() -> &'static [Requirement] {
    // SAFETY: `devlib_rows` holds only `Requirement`s: those `library!` and a table's expansion
    // place, and the anchor.
    unsafe {
        section(
            &raw const __start_devlib_rows,
            &raw const __stop_devlib_rows,
        )
    }
}

/// No row: Miri lays out no section.
#[cfg(miri)]
fn section_rows() -> &'static [Requirement] {
    &[]
}

/// Every table record, devlib's anchor included.
#[cfg(not(miri))]
fn section_tables() -> &'static [TableRecord] {
    // SAFETY: `devlib_tables` holds only `TableRecord`s: those a table's expansion places, and
    // the anchor.
    unsafe {
        section(
            &raw const __start_devlib_tables,
            &raw const __stop_devlib_tables,
        )
    }
}

/// No table record: Miri lays out no section.
#[cfg(miri)]
fn section_tables() -> &'static [TableRecord] {
    &[]
}

/// The union for one library: every row of every crate linked in that names it.
pub(crate) fn union_of(library: &'static str) -> impl Iterator<Item = &'static Requirement> {
    section_rows()
        .iter()
        .filter(move |r| !r.library.is_empty() && r.library == library)
}

/// Whether `row` is one the fold saw: a row in the section, not a copy of one elsewhere.
pub(crate) fn in_union(row: &Requirement) -> bool {
    section_rows()
        .as_ptr_range()
        .contains(&core::ptr::from_ref(row))
}

/// The consumers of `library` whose tables have resolved so far in `w`: a library's status
/// reads them.
pub(crate) fn resolved_consumers<W: World>(
    w: &W,
    library: &'static str,
) -> impl Iterator<Item = &'static str> {
    section_tables()
        .iter()
        .filter(move |t| !t.library.is_empty() && t.library == library)
        .filter(|t| resolved_flag(w, t.resolved).load(Ordering::Acquire))
        .map(|t| t.consumer)
}

#[cfg(test)]
mod tests {
    use super::{Requirement, in_union, section, section_rows, union_of};
    use crate::Version;

    #[used]
    #[unsafe(link_section = "devlib_rows")]
    static UNIT_ROWS: [Requirement; 2] = [
        Requirement {
            library: "UnitLib",
            capability: "unit:a",
            consumer: "unit",
            required: Version::number(3),
        },
        Requirement {
            library: "UnitLib",
            capability: "unit:b",
            consumer: "unit",
            required: Version::number(5),
        },
    ];

    #[cfg_attr(
        miri,
        ignore = "reads the linker's __start_/__stop_ section bounds, which Miri does not lay out"
    )]
    #[test]
    fn the_section_holds_the_anchor_and_every_row() {
        assert!(section_rows().iter().any(|r| r.library.is_empty()));
        let unit: Vec<_> = union_of("UnitLib").map(|r| r.capability).collect();
        assert_eq!(unit, ["unit:a", "unit:b"]);
        assert!(union_of("").next().is_none());
        assert!(in_union(&UNIT_ROWS[1]));
        let copy = UNIT_ROWS[1];
        assert!(!in_union(&copy));
    }

    /// `section` over entries laid end to end, as the linker lays a section: the Miri lane's check
    /// of its slice, which the linker's own bounds cannot give it.
    #[test]
    fn a_section_is_its_entries_end_to_end() {
        static ROWS: [Requirement; 3] = [
            Requirement {
                library: "A",
                capability: "a",
                consumer: "unit",
                required: Version::number(1),
            },
            Requirement {
                library: "B",
                capability: "b",
                consumer: "unit",
                required: Version::release("2.0"),
            },
            Requirement {
                library: "C",
                capability: "c",
                consumer: "unit",
                required: Version::node("C_1.0"),
            },
        ];
        let range = ROWS.as_ptr_range();
        // SAFETY: `range` bounds one array of `Requirement`s, laid end to end.
        let all = unsafe { section(range.start, range.end) };
        assert_eq!(all, &ROWS);
        // SAFETY: an empty range of the same array.
        let none = unsafe { section(range.end, range.end) };
        assert!(none.is_empty());
    }
}
