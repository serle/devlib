//! The status report: what each library the program names was found as, the union of rows
//! behind its floor, and which consumers have resolved.

use core::fmt;

use worldports::World;

use std::path::PathBuf;

use crate::binding::Bound;
use crate::decl::Declaration;
use crate::{Library, LoadError, Origin, Requirement, Version, rows};

/// What one library, or one device, was found as: the doctor's line.
#[derive(Clone, Debug)]
pub struct Status {
    library: &'static str,
    rows: Vec<Requirement>,
    floor: Option<&'static Requirement>,
    resolved: Vec<&'static str>,
    outcome: Result<(), LoadError>,
    line: Line,
}

impl Status {
    /// The declaration's name (`"Cuda"`), or the device's component.
    #[must_use]
    pub fn library(&self) -> &'static str {
        self.library
    }

    /// The row that sets the floor of the version's shape; `None` when no row of that shape
    /// names the library, for a report-only library, and for a device.
    #[must_use]
    pub fn floor(&self) -> Option<&'static Requirement> {
        self.floor
    }

    /// The union: every row of every consumer linked in that names the library.
    #[must_use]
    pub fn rows(&self) -> &[Requirement] {
        &self.rows
    }

    /// The consumers whose tables over the library have resolved so far.
    #[must_use]
    pub fn resolved(&self) -> &[&'static str] {
        &self.resolved
    }

    /// The binding's own result, or the device's check.
    ///
    /// # Errors
    ///
    /// The refusal the binding cached, or the device's.
    pub fn outcome(&self) -> Result<(), LoadError> {
        self.outcome
    }

    /// A device's status on a route: no rows, no floor row and no consumers.
    #[cfg(feature = "firmware")]
    pub(crate) fn device(
        component: &'static str,
        outcome: Result<(), LoadError>,
        line: DeviceLine,
    ) -> Self {
        Self {
            library: component,
            rows: Vec::new(),
            floor: None,
            resolved: Vec::new(),
            outcome,
            line: Line::Device(line),
        }
    }
}

/// What the doctor's line prints beyond the accessors.
#[derive(Clone, Debug)]
enum Line {
    Library(LibraryLine),
    #[cfg(feature = "firmware")]
    Device(DeviceLine),
}

#[derive(Clone, Debug)]
struct LibraryLine {
    /// The soname the line names: the first, or the one that failed to open.
    soname: &'static str,
    /// For a soname that failed to open after others opened: the first soname, and how many
    /// opened before it.
    after: Option<(&'static str, usize)>,
    found: Found,
    release_floor: Option<&'static Requirement>,
    line: Option<(u32, u32)>,
    report_only: bool,
    /// The version is the release the declaration names, read from nothing.
    pinned: bool,
    rows_incomplete: bool,
    /// What the line says of the library's set, each entry a line of its own: `needs: ..` per
    /// member at fault (an optional member left out, or the member that is not installed),
    /// and `set: ..` where a file was found nowhere, saying where a set's files are looked for.
    needs: Vec<String>,
    /// Every file the process holds under the line's soname, when it holds more than one.
    copies: Vec<String>,
    /// `LD_PRELOAD`'s libraries, when it names any, each one the process does not hold marked.
    preload: Option<String>,
    /// `/etc/ld.so.preload`'s libraries, when it names any, marked as `preload`'s are.
    system_preload: Option<String>,
}

#[derive(Clone, Debug)]
enum Found {
    /// No copy opened: the loader's reason, when it is more than the soname's own absence, and
    /// whether a file was found and did not load (the line then says "failed to load").
    Absent { why: Option<String>, found: bool },
    Present {
        version: Version,
        /// The release read beside the nodes, for a declaration that reads one.
        release: Option<Version>,
        /// Known for a library bound; a refused one names only the version it found.
        origin: Option<Origin>,
    },
}

/// A device's line: its name, the firmware found, and the family's floor on the route.
#[cfg(feature = "firmware")]
#[derive(Clone, Debug)]
pub(crate) struct DeviceLine {
    pub(crate) name: String,
    pub(crate) found: Option<Version>,
    /// The floor of the device's family on the route, and the family.
    pub(crate) floor: Option<(Version, &'static str)>,
    /// Said in place of "ok" when nothing was checked.
    pub(crate) vacuous: Option<String>,
}

/// The libraries a report covers: one library, or a tuple of them (`(Cuda, Ibverbs, Dpdk)`).
///
/// A tuple holds up to twelve, and an element may itself be a tuple, so a crate over several
/// libraries can name them once (`pub type Libraries = (A, B);`) for its users to list.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a library, or a tuple of libraries",
    label = "not what a report covers",
    note = "`report::<(devlib_cuda::Cuda, devlib_ibverbs::Ibverbs)>(&w)` names each library by its type; a tuple holds up to twelve, and may hold tuples"
)]
pub trait Libraries: listed::Listed {}

impl<T: listed::Listed> Libraries for T {}

mod listed {
    use worldports::World;

    use super::{Status, status};
    use crate::Library;

    /// Seals `Libraries`, and holds what it does.
    pub trait Listed {
        /// Adds the status of each library, in the order written.
        fn list<W: World>(w: &W, all: &mut Vec<Status>);
    }

    impl<L: Library> Listed for L {
        fn list<W: World>(w: &W, all: &mut Vec<Status>) {
            all.push(status::<L>(w));
        }
    }

    macro_rules! tuples {
        ($($l:ident)*) => {
            impl<$($l: Listed),*> Listed for ($($l,)*) {
                fn list<W: World>(w: &W, all: &mut Vec<Status>) {
                    let _ = (w, &all);
                    $($l::list(w, all);)*
                }
            }
        };
    }
    tuples!();
    tuples!(A);
    tuples!(A B);
    tuples!(A B C);
    tuples!(A B C D);
    tuples!(A B C D E);
    tuples!(A B C D E F);
    tuples!(A B C D E F G);
    tuples!(A B C D E F G H);
    tuples!(A B C D E F G H I);
    tuples!(A B C D E F G H I J);
    tuples!(A B C D E F G H I J K);
    tuples!(A B C D E F G H I J K M);
}

/// Binds each library of `L` in world `w` and returns one `Status` each, sorted by the soname
/// each names, so two binaries' reports compare line by line. A library named twice
/// is reported once.
///
/// The report covers the libraries `L` names, not every library linked in: a library's own
/// calls are told to the world as its type declares them, and only a name gives the type.
/// Binding is what each library's first use would do anyway, with the same answer.
///
/// # Examples
///
/// ```no_run
/// use devlib_bpf::Bpf;
/// use devlib_vulkan::Vulkan;
/// use worldports_host::Host;
///
/// for status in devlib::report::<(Bpf, Vulkan)>(&Host) {
///     println!("{status}");
/// }
/// ```
#[must_use]
pub fn report<L: Libraries>(w: &impl World) -> Vec<Status> {
    let mut all = Vec::new();
    L::list(w, &mut all);
    // Two declarations over one soname (the test fixtures) by declaration name, so the order
    // never depends on the order written.
    all.sort_by(|a, b| (a.head(), a.library).cmp(&(b.head(), b.library)));
    all.dedup_by(|a, b| a.library == b.library && a.head() == b.head());
    all
}

/// Binds library `L` in world `w` and returns what it was found as: one line of a report.
///
/// Each call devlib makes into the library while it opens (its version function) is told to
/// `w`, as in any other first use; a refusal, the world's included, is the status's outcome.
#[must_use]
pub fn status<L: Library>(w: &impl World) -> Status {
    use crate::binding;
    use worldports::Threads;

    // A bind another thread has in flight is waited out, one look per turn of the world's
    // threads: a line that said "not yet" would tell the operator nothing.
    let bound = loop {
        match binding::bind::<L, _>(w) {
            Err(LoadError::NotYet { .. }) => w.threads().yield_now(),
            bound => break bound,
        }
    };
    status_of(w, L::DECL, bound)
}

/// The libraries a preload list names (`LD_PRELOAD`, or `/etc/ld.so.preload`'s text),
/// separated by spaces, colons or newlines, each the process does not hold among `mapped`
/// marked "(not mapped)"; `None` when it names none. A name with a `/` is a path, matched
/// whole; a bare name is matched against each file's name. Read by a library's status, and
/// tested in every feature set.
fn preload_list(text: &str, mapped: &[PathBuf]) -> Option<String> {
    use std::path::Path;

    let held = |name: &str| {
        mapped.iter().any(|f| {
            if name.contains('/') {
                f == Path::new(name)
            } else {
                f.file_name().is_some_and(|n| n == name)
            }
        })
    };
    let names: Vec<String> = text
        .split(|c: char| c.is_whitespace() || c == ':')
        .filter(|n| !n.is_empty())
        .map(|n| {
            if held(n) {
                n.to_owned()
            } else {
                format!("{n} (not mapped)")
            }
        })
        .collect();
    (!names.is_empty()).then(|| names.join(" "))
}

/// Every file in `mapped` named `soname`, when there is more than one: two copies of one
/// library in the process. Read by a library's status, and tested in every feature set.
fn copies_of(soname: &str, mapped: &[PathBuf]) -> Vec<String> {
    let copies: Vec<String> = mapped
        .iter()
        .filter(|f| f.file_name().is_some_and(|n| n == soname))
        .map(|f| f.display().to_string())
        .collect();
    if copies.len() > 1 { copies } else { Vec::new() }
}

/// The status in `w` of the library `d` declares, bound as `bound`: folds its union.
fn status_of<W: World>(
    w: &W,
    d: &'static Declaration,
    bound: Result<&'static Bound, LoadError>,
) -> Status {
    use crate::binding::{self, SetFailure, highest};
    use crate::decl::{Comparison, release_reading};
    use crate::dl;
    use worldports::{Env, Fs, LoadFailure};

    let union: Vec<&'static Requirement> = rows::union_of(d.name).collect();
    let report_only = matches!(d.compare, Comparison::Report);
    let floor = if report_only {
        None
    } else {
        highest(union.iter().copied(), d.shape())
    };
    let release_floor = (!report_only && release_reading(d))
        .then(|| highest(union.iter().copied(), Version::release("0")))
        .flatten();
    let name = |i: usize| d.sonames[i].name.to_str().unwrap_or("?");
    let mut soname = name(0);
    let mut after = None;
    let mut needs = Vec::new();
    let found = match bound {
        Ok(b) => {
            needs.extend(b.left_out().iter().map(|m| left_out_line(m)));
            Found::Present {
                version: b.version(),
                release: b.release(),
                origin: Some(b.origin()),
            }
        }
        // The sonames opened before the one that failed stay open: the
        // first not in the link map is the one the refusal is about.
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            let set = binding::why_set_not_opened(w, d);
            let declared =
                |absent: &core::ffi::CStr| d.sonames.iter().position(|s| s.name == absent);
            let missing = match &set {
                // A set loads all or none: the line names the declared file that is not
                // installed, and the first for any other failure.
                Some(SetFailure {
                    why: LoadFailure::Absent { soname, .. },
                    ..
                }) => declared(soname).unwrap_or(0),
                Some(_) => 0,
                None => d
                    .sonames
                    .iter()
                    .position(|s| dl::mapped(w.loader(), s.name).is_none())
                    .unwrap_or(0),
            };
            soname = name(missing);
            after = (set.is_none() && missing > 0).then(|| (name(0), missing));
            match set {
                Some(SetFailure { why, left_out }) => {
                    needs.extend(left_out.iter().map(|m| left_out_line(m)));
                    match &why {
                        LoadFailure::Absent { soname, .. } if declared(soname).is_some() => {
                            needs.push(SET_SEARCH.to_owned());
                            Found::Absent {
                                why: None,
                                found: false,
                            }
                        }
                        // A file the library's own files need is not installed: the library
                        // is absent for want of it, and the line says which and how the
                        // loader put it.
                        LoadFailure::Absent { soname, .. } => {
                            let member = soname.to_string_lossy();
                            needs.push(format!("needs: {member} (not installed)"));
                            needs.push(SET_SEARCH.to_owned());
                            Found::Absent {
                                why: Some(why.to_string()),
                                found: false,
                            }
                        }
                        // The members were found and the set did not load: the list is a file
                        // short, a member's own dependency is missing, an initialiser failed.
                        _ => Found::Absent {
                            why: Some(why.to_string()),
                            found: true,
                        },
                    }
                }
                None => Found::Absent {
                    // The plain absence (no file of that name) says nothing the line does
                    // not; any other failure (a dependency missing, a wrong ELF class, a
                    // constructor that failed) is a copy that did not load, and the line says
                    // why.
                    why: match binding::why_not_opened(w, d.sonames[missing].name) {
                        Some(why @ LoadFailure::NotLoaded { .. }) => Some(why.to_string()),
                        _ => None,
                    },
                    found: true,
                },
            }
        }
        Err(LoadError::DriverTooOld { found, .. } | LoadError::Mismatch { found, .. }) => {
            Found::Present {
                version: found,
                release: None,
                origin: None,
            }
        }
        // Nothing was read: an entry missing, a call that failed, another thread still binding,
        // another loader's value.
        Err(
            LoadError::NotOffered { .. }
            | LoadError::CallFailed { .. }
            | LoadError::NotYet { .. }
            | LoadError::OtherLoader { .. },
        ) => Found::Present {
            version: Version::unknown(),
            release: None,
            origin: None,
        },
    };
    let mapped = dl::mapped_files(w.loader());
    let preload = |text: Option<String>| text.as_deref().and_then(|t| preload_list(t, &mapped));
    let mut resolved: Vec<&'static str> = Vec::new();
    for consumer in rows::resolved_consumers(w, d.name) {
        if !resolved.contains(&consumer) {
            resolved.push(consumer);
        }
    }
    Status {
        library: d.name,
        rows: union.iter().map(|r| **r).collect(),
        floor,
        resolved,
        outcome: bound.map(|_| ()),
        line: Line::Library(LibraryLine {
            soname,
            after,
            found,
            release_floor,
            line: match d.compare {
                Comparison::Line { major, minor } => Some((major, minor)),
                _ => None,
            },
            // A pinned library has tables, and an outcome of its own: "ok", or its refusal.
            report_only: report_only && !d.pinned(),
            pinned: d.pinned(),
            rows_incomplete: bound.is_ok_and(Bound::rows_incomplete),
            needs,
            copies: copies_of(soname, &mapped),
            preload: preload(w.env().var("LD_PRELOAD")),
            system_preload: preload(w.fs().read_to_string("/etc/ld.so.preload").ok()),
        }),
    }
}

/// What the line says of an optional member of the library's set that was found nowhere.
fn left_out_line(member: &core::ffi::CStr) -> String {
    format!("needs: {} left out (optional)", member.to_string_lossy())
}

/// Where a set's files are looked for, said when one was found nowhere: a set is opened
/// through an object of devlib's own, so the loader does not search the program's `RUNPATH`
/// for its members, as it does for a file opened alone.
const SET_SEARCH: &str = "set: its files are looked for in the loader's cache and \
                          LD_LIBRARY_PATH, not through the program's RUNPATH";

/// The outcome column: "ok", or the refusal, without the name when it is the line's own.
fn outcome_text(outcome: Result<(), LoadError>, own: &str) -> String {
    match outcome {
        Ok(()) => "ok".to_owned(),
        Err(e) => {
            let text = e.to_string();
            text.strip_prefix(own)
                .and_then(|t| t.strip_prefix(": "))
                .map_or_else(|| text.clone(), str::to_owned)
        }
    }
}

/// The columns between the first and the outcome are three spaces apart.
const GAP: &str = "   ";

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.line {
            Line::Library(line) => self.fmt_library(line, f),
            #[cfg(feature = "firmware")]
            Line::Device(line) => self.fmt_device(line, f),
        }
    }
}

impl Status {
    /// What the line starts with: the soname, or the device's name.
    fn head(&self) -> &str {
        match &self.line {
            Line::Library(line) => line.soname,
            #[cfg(feature = "firmware")]
            Line::Device(line) => &line.name,
        }
    }

    fn fmt_library(&self, line: &LibraryLine, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:<16}  ", line.soname)?;
        match &line.found {
            Found::Absent { why, found } => {
                f.write_str(if why.is_some() && *found {
                    "failed to load"
                } else {
                    "absent"
                })?;
                match line.after {
                    Some((first, 1)) => write!(f, " ({first} found)")?,
                    Some((first, _)) => write!(f, " ({first} and the others before it found)")?,
                    None => {}
                }
            }
            Found::Present {
                version,
                release,
                origin,
            } => {
                write!(f, "found {version}")?;
                if let Some(release) = release {
                    write!(f, ", release {release}")?;
                }
                match origin {
                    // Nothing answered the release: it is the one the sonames belong to.
                    Some(_) if line.pinned => f.write_str(" (by soname)")?,
                    Some(Origin::Opened) => f.write_str(" (opened)")?,
                    Some(Origin::InProcess) => f.write_str(" (in process)")?,
                    None => {}
                }
            }
        }
        match (self.floor, line.release_floor) {
            (Some(v), Some(r)) => {
                write!(f, "{GAP}floor {}, release {}", v.required, r.required)?;
            }
            (Some(v), None) => write!(f, "{GAP}floor {}", v.required)?,
            (None, Some(r)) => write!(f, "{GAP}floor release {}", r.required)?,
            (None, None) => {}
        }
        if let (Some((major, minor)), true) = (line.line, self.floor.is_some()) {
            write!(f, " (line {major}.{minor})")?;
        }
        match self.outcome {
            // Reported, never refused: found or absent, and nothing else.
            Ok(()) | Err(LoadError::NotOffered { symbol: None, .. }) if line.report_only => {
                write!(f, "{GAP}report only")?
            }
            outcome => write!(f, "{GAP}{}", outcome_text(outcome, self.library))?,
        }
        // The rows that set a floor first, each marked, then the rest of the union.
        let marked = [
            (self.floor, "sets the floor"),
            (line.release_floor, "sets the release floor"),
        ];
        for (row, mark) in marked.iter().filter_map(|(r, m)| Some((r.as_ref()?, m))) {
            let required = row.required.to_string();
            write!(
                f,
                "\n  {:<9} {:<22} {required:<7} \u{25c4} {mark}",
                row.consumer, row.capability
            )?;
        }
        let is_marked = |r: &Requirement| marked.iter().any(|(m, _)| m.is_some_and(|m| m == r));
        for row in self.rows.iter().filter(|r| !is_marked(r)) {
            write!(
                f,
                "\n  {:<9} {:<22} {}",
                row.consumer, row.capability, row.required
            )?;
        }
        if !self.resolved.is_empty() {
            write!(f, "\n  resolved: {}", self.resolved.join(", "))?;
        }
        if line.rows_incomplete {
            f.write_str("\n  rows incomplete")?;
        }
        for member in &line.needs {
            write!(f, "\n  {member}")?;
        }
        if let Found::Absent { why: Some(why), .. } = &line.found {
            write!(f, "\n  loader: {why}")?;
        }
        if !line.copies.is_empty() {
            write!(f, "\n  copies: {}", line.copies.join(", "))?;
        }
        if let Some(preload) = &line.preload {
            write!(f, "\n  LD_PRELOAD: {preload}")?;
        }
        if let Some(preload) = &line.system_preload {
            write!(f, "\n  /etc/ld.so.preload: {preload}")?;
        }
        Ok(())
    }

    #[cfg(feature = "firmware")]
    fn fmt_device(&self, line: &DeviceLine, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let head = format!("{} firmware", line.name);
        write!(f, "{head:<16}  ")?;
        match line.found {
            Some(v) => write!(f, "found {v}")?,
            None => f.write_str("absent")?,
        }
        if let Some((floor, family)) = line.floor {
            write!(f, "{GAP}floor {floor} ({family})")?;
        }
        match (self.outcome, &line.vacuous) {
            (Ok(()), Some(note)) => write!(f, "{GAP}{note}"),
            (outcome, _) => write!(f, "{GAP}{}", outcome_text(outcome, self.library)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{copies_of, preload_list};

    #[test]
    fn a_preload_list_is_its_names_each_not_held_marked() {
        let mapped = [
            PathBuf::from("/usr/lib/libmon.so"),
            PathBuf::from("/lib/x86_64-linux-gnu/libx.so"),
        ];
        assert_eq!(preload_list("", &mapped), None);
        assert_eq!(preload_list("  \n\n", &mapped), None);
        assert_eq!(
            preload_list("/usr/lib/libmon.so\n/opt/libtrace.so  libx.so:\n", &mapped),
            Some("/usr/lib/libmon.so /opt/libtrace.so (not mapped) libx.so".to_owned())
        );
        assert_eq!(
            preload_list("/opt/libmon.so", &mapped),
            Some("/opt/libmon.so (not mapped)".to_owned()),
            "a path is matched whole"
        );
        assert_eq!(
            preload_list("libabsent.so", &mapped),
            Some("libabsent.so (not mapped)".to_owned()),
            "a bare name is matched against each file's name"
        );
    }

    #[test]
    fn two_files_of_one_soname_are_its_copies() {
        let one = [
            PathBuf::from("/lib/x86_64-linux-gnu/libcuda.so.1"),
            PathBuf::from("/lib/x86_64-linux-gnu/libcudart.so.12"),
        ];
        assert!(copies_of("libcuda.so.1", &one).is_empty());
        let two = [
            PathBuf::from("/opt/vendor/lib/libcuda.so.1"),
            PathBuf::from("/lib/x86_64-linux-gnu/libcuda.so.1"),
        ];
        assert_eq!(
            copies_of("libcuda.so.1", &two),
            [
                "/opt/vendor/lib/libcuda.so.1",
                "/lib/x86_64-linux-gnu/libcuda.so.1"
            ]
        );
    }
}
