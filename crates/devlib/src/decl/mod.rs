//! The declaration vocabulary, its build-time checks and the shared version readers.
//!
//! What a family's crate names when it declares its library: `library!` writes a declaration
//! from its `key: value` block, and the block names the readers and askers here, or the
//! family's own. A consumer names none of it; the `#[devlib::table]` expansion reaches the
//! checks through `devlib::__private`.

use core::cmp::Ordering;
use core::ffi::{CStr, c_void};
use core::ptr::NonNull;

use crate::{LoadError, Requirement, Version};

pub mod call;
#[expect(
    non_camel_case_types,
    reason = "a reader is named as the row that names it writes it"
)]
pub mod read;

/// A release read from the bound object's real file name: its dotted part `part`, counted after
/// `.so.` (part 2 of `libibverbs.so.1.15.61.0` is `61`).
#[derive(Clone, Copy, Debug)]
pub struct FileName {
    /// The part, from 0.
    pub part: usize,
}

impl FileName {
    /// Reads the release from the file the loader `l` maps over `at`: see
    /// [`read::file_name_part`].
    pub(crate) fn read(
        self,
        l: &impl worldports::Loader,
        at: NonNull<c_void>,
    ) -> Result<Version, LoadError> {
        read::file_name_part(l, at, self.part)
    }
}

/// A symbol version node and the symbol `dlvsym` probes it with.
#[derive(Clone, Copy, Debug)]
pub struct Node {
    /// The node (`IBVERBS_1.12`).
    pub node: &'static str,
    /// A symbol defined at that node (`ibv_reg_dmabuf_mr`).
    pub witness: &'static CStr,
}

/// How a library's version is read.
#[derive(Clone, Copy, Debug)]
pub enum Source {
    /// A version function, read by the reader its row names.
    Function {
        /// The version function.
        symbol: &'static CStr,
        /// The shape its reader reads.
        shape: Version,
    },
    /// Two version functions read together (libbpf's `libbpf_major_version` and
    /// `libbpf_minor_version`): both in the copy's own object, or the copy is refused; either
    /// absent, the version is unread. The first is the probe.
    Pair {
        /// The two functions, in the order the reader takes them.
        symbols: [&'static CStr; 2],
        /// The shape their reader reads.
        shape: Version,
    },
    /// No version function: the newest node whose witness `dlvsym` finds.
    Node {
        /// The nodes, oldest first.
        nodes: &'static [Node],
        /// A second reading, a release, that rows of the release shape compare against
        /// (libibverbs: rdma-core's release, from the library's file name), read from the file
        /// that maps the newest node's witness, an address inside the bound object.
        release: Option<FileName>,
    },
    /// No version function and no node: the release the declaration names, which its sonames
    /// belong to. Nothing is called and nothing is read, so the report says how the release was
    /// come by (`found 26.01 (by soname)`), and another release that kept every declared soname
    /// reads the same.
    Pinned {
        /// The release named.
        release: Version,
    },
}

/// One object of a library: its soname, the symbol the in-process step probes it with, and the
/// version function it carries beside the first soname's, if any.
#[derive(Clone, Copy, Debug)]
pub struct Soname {
    /// The soname (`librte_ethdev.so.26`).
    pub name: &'static CStr,
    /// A symbol this object defines, which the in-process step asks the process for. `None` for the
    /// first soname, whose probe is the declaration's (its version function, or its oldest node's
    /// witness); required for every later one, so a later soname's lookup never lands in the first
    /// one's object.
    pub witness: Option<&'static CStr>,
    /// This object's own version function, read with the declaration's reader and checked like
    /// the first soname's version (DOCA's four packages, each in the 3.6 line). `None` for the
    /// first soname, whose version is the declaration's `version`.
    pub version: Option<&'static CStr>,
}

impl Soname {
    /// A soname with no witness and no version function of its own: the first soname's form.
    #[must_use]
    pub const fn named(name: &'static CStr) -> Self {
        Self {
            name,
            witness: None,
            version: None,
        }
    }

    /// The symbol the in-process step probes this soname with.
    #[must_use]
    pub const fn witness(self, symbol: &'static CStr) -> Self {
        Self {
            witness: Some(symbol),
            ..self
        }
    }

    /// This soname's own version function.
    #[must_use]
    pub const fn version(self, symbol: &'static CStr) -> Self {
        Self {
            version: Some(symbol),
            ..self
        }
    }
}

/// A file a declaration's own files use and do not record: a member of the declaration's set.
///
/// The files carry no `DT_NEEDED` entry for it, so it is loaded with the sonames into one
/// scope. It is never bound: the library has no row in it, no witness for it and no line of
/// the report for it.
#[derive(Clone, Copy, Debug)]
pub struct Need {
    /// The soname (`librte_eal.so.26`).
    pub name: &'static CStr,
    /// Whether the set is opened again without this file when it is found nowhere (a file the
    /// vendor's build may leave out).
    pub optional: bool,
}

impl Need {
    /// A file the set does not open without.
    #[must_use]
    pub const fn named(name: &'static CStr) -> Self {
        Self {
            name,
            optional: false,
        }
    }

    /// The same file, left out of the set when it is found nowhere.
    #[must_use]
    pub const fn optional(self) -> Self {
        Self {
            optional: true,
            ..self
        }
    }
}

/// How the version is compared.
#[derive(Clone, Copy, Debug)]
pub enum Comparison {
    /// At or above the floor.
    Minimum,
    /// The floor from below, and `major.minor` from above; only (major, minor) compare.
    Line {
        /// The line's major.
        major: u32,
        /// The line's minor.
        minor: u32,
    },
    /// Equal to the value a function of the library's own module reads.
    Match {
        /// Reads the expected value.
        expected: fn() -> Result<Version, LoadError>,
    },
    /// No check: the version is reported only.
    Report,
}

/// How a table's symbols resolve.
#[derive(Clone, Copy, Debug)]
pub enum Resolution {
    /// `dlsym` through the handle.
    Dlsym,
    /// `dlvsym` with each entry's node.
    Dlvsym,
    /// The vendor's entry-point getter, asked for each entry as its row's `ask` says.
    Getter {
        /// The getter function.
        symbol: &'static CStr,
        /// Whether the getter takes the version an entry is asked at.
        takes_version: bool,
    },
}

/// A library's declaration: `library!` writes one per library.
#[derive(Debug)]
pub struct Declaration {
    #[doc(hidden)]
    pub name: &'static str,
    #[doc(hidden)]
    pub sonames: &'static [Soname],
    /// What the sonames' files use and do not record: with `sonames`, the library's set, opened
    /// as one. Empty for a library whose files load alone.
    #[doc(hidden)]
    pub needs: &'static [Need],
    #[doc(hidden)]
    pub version: Source,
    #[doc(hidden)]
    pub compare: Comparison,
    #[doc(hidden)]
    pub resolve: Option<Resolution>,
    #[doc(hidden)]
    pub per_device: Option<Resolution>,
    /// Whether each version node's name ends in the release it came in (`nodes:
    /// named_by_release`), so that a release floor covers a node.
    #[doc(hidden)]
    pub nodes_by_release: bool,
    #[doc(hidden)]
    pub rows: &'static [Requirement],
}

impl Declaration {
    /// The shape of the library's version.
    pub(crate) const fn shape(&self) -> Version {
        match self.version {
            Source::Function { shape, .. } | Source::Pair { shape, .. } => shape,
            Source::Node { nodes, .. } => Version::node(nodes[0].node),
            Source::Pinned { release } => release,
        }
    }

    /// Whether the version is the release the declaration names, read from nothing.
    pub(crate) const fn pinned(&self) -> bool {
        matches!(self.version, Source::Pinned { .. })
    }

    /// The symbol the in-process step asks the process for: the version
    /// function, the oldest node's witness, or, for a pinned version, the first soname's own
    /// witness. `None` only for a declaration `check_declaration` refuses.
    pub(crate) const fn probe(&self) -> Option<&'static CStr> {
        match self.version {
            Source::Function { symbol, .. } => Some(symbol),
            Source::Pair { symbols, .. } => Some(symbols[0]),
            Source::Node { nodes, .. } => Some(nodes[0].witness),
            Source::Pinned { .. } => self.sonames[0].witness,
        }
    }

    /// The symbol the in-process step probes soname `i` with: the declaration's probe for the
    /// first, the soname's own witness for every later one.
    pub(crate) fn witness(&self, i: usize) -> Option<&'static CStr> {
        match i {
            0 => self.probe(),
            _ => self.sonames.get(i)?.witness,
        }
    }

    /// Whether a table's entries resolve by symbol version node.
    pub(crate) const fn by_node(&self) -> bool {
        matches!(self.resolve, Some(Resolution::Dlvsym))
    }
}

/// Checks a declaration as a whole, at build time.
///
/// A declaration that gives no `resolve` is report-only, and compares nothing
/// (`Comparison::Report`); it names at least one soname; its nodes, if any, are listed oldest
/// first, none of them `PRIVATE`; and a pinned version, which is named and not read, is
/// reported and never compared, with the first soname's own witness as the probe.
///
/// # Panics
///
/// At build time, with the message the declaration's author reads, when the check fails.
pub const fn check_declaration(d: &Declaration) {
    assert!(
        d.resolve.is_some() || matches!(d.compare, Comparison::Report),
        "a library without `resolve` is report-only: its comparison is Comparison::Report"
    );
    assert!(!d.sonames.is_empty(), "a library names at least one soname");
    if d.pinned() {
        assert!(
            matches!(d.compare, Comparison::Report),
            "a pinned version is named, not read: its comparison is `report`"
        );
        assert!(
            d.sonames[0].witness.is_some() && d.sonames[0].version.is_none(),
            "a pinned version gives no probe: the first soname names a witness of its own"
        );
    } else {
        assert!(
            d.sonames[0].witness.is_none() && d.sonames[0].version.is_none(),
            "the first soname's probe and version are the declaration's"
        );
    }
    let mut i = 1;
    while i < d.sonames.len() {
        assert!(
            d.sonames[i].witness.is_some(),
            "every soname after the first names a witness of its own"
        );
        assert!(
            d.sonames[i].version.is_none() || matches!(d.version, Source::Function { .. }),
            "a soname's own version function is read with the declaration's reader"
        );
        i += 1;
    }
    if let Source::Node { nodes, .. } = d.version {
        assert!(
            !nodes.is_empty(),
            "a node-versioned library lists at least one node"
        );
        let mut i = 0;
        while i < nodes.len() {
            assert!(
                Version::node(nodes[i].node).orderable_node()
                    && Version::node(nodes[i].node).same_shape(Version::node(nodes[0].node)),
                "a listed node is ordered within the first node's prefix, and never PRIVATE"
            );
            if i > 0 {
                assert!(
                    matches!(
                        Version::node(nodes[i].node).cmp_const(Version::node(nodes[i - 1].node)),
                        Some(Ordering::Greater)
                    ),
                    "a library's nodes are listed oldest first"
                );
            }
            i += 1;
        }
    }
}

pub(crate) const fn str_eq(a: &str, b: &str) -> bool {
    bytes_eq(a.as_bytes(), b.as_bytes())
}

pub(crate) const fn bytes_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// The declaration's name, for a table's rows and record.
pub const fn name<L: crate::Library>() -> &'static str {
    L::DECL.name
}

/// A table over a report-only library fails to build.
///
/// # Panics
///
/// At build time, with the message the table's author reads, when the check fails.
pub const fn check_table(d: &Declaration) {
    assert!(
        d.resolve.is_some(),
        "a report-only library resolves nothing: no table builds over it"
    );
}

/// A table over a getter library names the version its signatures are written against.
///
/// That is a row of the version's shape, its own or the declaration's. A table
/// with a row of another shape is refused by `check_row` already, so only a table with no row at
/// all fails here.
///
/// # Panics
///
/// At build time, with the message the table's author reads, when the check fails.
pub const fn check_getter_version(d: &Declaration, at: Option<Version>, rows: usize) {
    let getter = matches!(d.resolve, Some(Resolution::Getter { .. }));
    assert!(
        !getter || at.is_some() || rows > 0,
        "a table over a getter library needs a row: the version its signatures are written against"
    );
}

/// Whether `v` has one of the shapes the declaration reads: its version's, or its second
/// reading's.
const fn readable(d: &Declaration, v: Version) -> bool {
    v.same_shape(d.shape()) || (release_reading(d) && v.same_shape(Version::release("0")))
}

/// Whether the declaration reads a release beside its nodes.
pub(crate) const fn release_reading(d: &Declaration) -> bool {
    matches!(
        d.version,
        Source::Node {
            release: Some(_),
            ..
        }
    )
}

/// A row has a shape its library reads, names a node the library lists, and is not above its
/// line.
///
/// # Panics
///
/// At build time, with the message the table's author reads, when the check fails.
pub const fn check_row(d: &Declaration, required: Version) {
    assert!(
        readable(d, required),
        "a row's version is not its library's shape"
    );
    if let (Source::Node { nodes, .. }, Some(node)) = (d.version, required.as_node()) {
        let mut i = 0;
        let mut found = false;
        while i < nodes.len() {
            found |= str_eq(nodes[i].node, node);
            i += 1;
        }
        assert!(found, "a row's node is not in its library's node list");
    }
    if let (Comparison::Line { .. }, Some(parts)) = (d.compare, required.release_parts()) {
        assert!(
            parts <= 2,
            "a row of a line library is major.minor: only (major, minor) compare"
        );
    }
    if let (Comparison::Line { major, minor }, Some((a, b))) = (d.compare, required.line()) {
        assert!(
            a < major || (a == major && b <= minor),
            "a row above its library's line can never be met"
        );
    }
}

/// The version a table's getter entries resolve at: the highest of its own rows of the
/// version's shape, or, with none, the highest of the declaration's own.
pub const fn table_version(d: &Declaration, rows: &[Version]) -> Option<Version> {
    let mut at = None;
    let mut i = 0;
    while i < rows.len() {
        if rows[i].same_shape(d.shape()) {
            at = max(at, rows[i]);
        }
        i += 1;
    }
    if at.is_none() {
        let mut i = 0;
        while i < d.rows.len() {
            if d.rows[i].required.same_shape(d.shape()) {
                at = max(at, d.rows[i].required);
            }
            i += 1;
        }
    }
    at
}

const fn max(at: Option<Version>, v: Version) -> Option<Version> {
    match at {
        Some(a) if !matches!(v.cmp_const(a), Some(Ordering::Greater)) => Some(a),
        _ => Some(v),
    }
}

/// An entry names its node exactly when its library versions its symbols, and that node is at
/// or below its table's highest row.
///
/// # Panics
///
/// At build time, with the message the table's author reads, when the check fails.
pub const fn check_entry(d: &Declaration, node: &[&'static str], at: Option<Version>) {
    let dlvsym = d.by_node();
    assert!(
        !dlvsym || !node.is_empty(),
        "a library that versions its symbols (Dlvsym) needs each entry's #[devlib(node = \"…\")]"
    );
    assert!(
        dlvsym || node.is_empty(),
        "only a library that versions its symbols (Dlvsym) takes #[devlib(node = \"…\")]"
    );
    if let [node] = node {
        // Covered when the table's version meets the entry's node, or the release the node's
        // name ends in where the library says its release through a function.
        let above = match at {
            Some(at) => !at.covers_node(node, d.nodes_by_release),
            None => true,
        };
        assert!(!above, "an entry's node is above every row of its table");
    }
}

/// An entry says the version it appeared in exactly when its library's getter takes one, and
/// that version is of the library's shape and at or below its table's highest row.
///
/// # Panics
///
/// At build time, with the message the table's author reads, when the check fails.
pub const fn check_since(d: &Declaration, since: Option<Version>, at: Option<Version>) {
    let asked = matches!(
        d.resolve,
        Some(Resolution::Getter {
            takes_version: true,
            ..
        })
    );
    assert!(
        !asked || since.is_some(),
        "this library's getter takes a version: each entry needs #[devlib(since = …)], the version it appeared in"
    );
    assert!(
        asked || since.is_none(),
        "only an entry asked of a getter that takes a version takes #[devlib(since = …)]"
    );
    if let Some(since) = since {
        assert!(
            since.same_shape(d.shape()),
            "an entry's `since` is a version of its library's shape"
        );
        // A table with no row of the shape is refused by `check_getter_version`, once.
        let above = match at {
            Some(at) => !at.meets(since),
            None => false,
        };
        assert!(!above, "an entry's `since` is above every row of its table");
    }
}
