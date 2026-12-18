//! One bind of one library: where each soname's copy is found, how its version is read, and
//! what the floor says of it.

use core::ffi::{CStr, c_void};
use core::ptr::NonNull;
use core::sync::atomic::AtomicBool;
use std::ffi::CString;
use std::sync::{Mutex, PoisonError};

use worldports::{LoadFailure, Loader, World, WorldCell};

use super::{Bound, Library, Origin};
use crate::decl::{Comparison, Declaration, Need, Source, release_reading};
use crate::dl::{self, Handle, Object, Scope};
use crate::{LoadError, Requirement, Version, rows};

/// How a soname's copy was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// A shared object already in the link map.
    Mapped,
    /// Linked statically into the executable, its symbols exported.
    Static,
    /// Opened by devlib.
    Opened,
}

impl Place {
    fn origin(self) -> Origin {
        match self {
            Self::Mapped | Self::Static => Origin::InProcess,
            Self::Opened => Origin::Opened,
        }
    }
}

/// One soname's copy: the handle to look its symbols up through, and its object.
#[derive(Clone, Copy, Debug)]
struct Located {
    handle: Handle,
    object: Object,
    place: Place,
}

/// Binds `L` in `w` now: each of its version functions is told to `w` as the entry `L`
/// declares.
pub(super) fn bind_now<L: Library, W: World>(w: &W) -> Result<Bound, LoadError> {
    let d = L::DECL;
    let (copies, left_out) = locate(w, d)?;
    let first = copies[0];
    let (version, release) = read::<L, W>(w, first)?;
    let floor = check(d, version, release)?;
    // Each later soname's own version function, read and checked as the first's is (DOCA's
    // four packages, each in the line).
    for (i, (soname, copy)) in d.sonames.iter().zip(&copies).enumerate().skip(1) {
        if let (Some(symbol), Source::Function { .. }) = (soname.version, d.version) {
            let version = read_function::<L, W>(w, *copy, symbol, i)?;
            check(d, version, None)?;
        }
    }
    Ok(Bound {
        decl: d,
        handles: copies.iter().map(|c| c.handle).collect(),
        objects: copies.iter().map(|c| c.object).collect(),
        version,
        release,
        left_out,
        origin: first.place.origin(),
        floor,
        rows_incomplete: AtomicBool::new(false),
    })
}

/// A copy that is not the library it claims to be, or two copies where one is allowed, naming
/// the symbol or soname found in the wrong place (`None` when there is none to name). Nothing
/// was read from it, so both versions are the unread one.
const fn mismatch(d: &Declaration, symbol: Option<&'static str>) -> LoadError {
    LoadError::Mismatch {
        library: d.name,
        found: Version::unknown(),
        expected: Version::unknown(),
        symbol,
    }
}

/// A `'static` C name as the `&'static str` a refusal carries.
fn text(name: &'static CStr) -> Option<&'static str> {
    name.to_str().ok()
}

const fn absent(d: &Declaration) -> LoadError {
    LoadError::NotOffered {
        library: d.name,
        symbol: None,
    }
}

/// The link-map lookup of a soname: its handle and object, when the process holds it.
fn mapped(l: &impl Loader, soname: &CStr) -> Option<(Handle, Object)> {
    let h = dl::mapped(l, soname)?;
    Some((h, dl::object_of(l, h)))
}

/// The executable's handle and object.
fn executable(l: &impl Loader) -> (Handle, Object) {
    let h = dl::main_program(l);
    (h, dl::object_of(l, h))
}

/// Why each soname that failed to open failed, as the loader classed it and in its words, for
/// the report: one entry per soname, written once, at its library's bind;
/// kept per world.
type NotOpened = Mutex<Vec<(&'static CStr, LoadFailure)>>;
static NOT_OPENED: WorldCell<NotOpened> = WorldCell::new();

/// The world's record of sonames that failed to open.
fn not_opened(w: &impl World) -> &'static NotOpened {
    // `install` always answers: an empty record loses to the one already there.
    w.install(&NOT_OPENED, Mutex::new(Vec::new()))
}

/// Why `soname` failed to open in `w`, when devlib tried and it did.
pub(crate) fn why_not_opened(w: &impl World, soname: &CStr) -> Option<LoadFailure> {
    let failed = not_opened(w).lock().unwrap_or_else(PoisonError::into_inner);
    failed
        .iter()
        .find(|(s, _)| *s == soname)
        .map(|(_, why)| why.clone())
}

/// Opens `soname`, which is not in the process, local to devlib: its symbols join no other
/// object's lookups. The object the open loaded is recorded as devlib's own (`ours`).
fn opened(
    w: &impl World,
    d: &Declaration,
    soname: &'static CStr,
    ours: &mut Vec<Object>,
) -> Result<Located, LoadError> {
    let l = w.loader();
    let handle = dl::open(l, soname).map_err(|why| {
        let mut failed = not_opened(w).lock().unwrap_or_else(PoisonError::into_inner);
        if !failed.iter().any(|(s, _)| *s == soname) {
            failed.push((soname, why));
        }
        absent(d)
    })?;
    let object = dl::object_of(l, handle);
    ours.push(object);
    Ok(Located {
        handle,
        object,
        place: Place::Opened,
    })
}

/// Why a library's set failed to open, for the report: the loader's failure, and the optional
/// members that had been left out by then.
#[derive(Clone, Debug)]
pub(crate) struct SetFailure {
    pub(crate) why: LoadFailure,
    pub(crate) left_out: Vec<&'static CStr>,
}

/// Each library whose set failed to open, by its declaration's name; written once, at its
/// bind; kept per world.
type SetsNotOpened = Mutex<Vec<(&'static str, SetFailure)>>;
static SETS_NOT_OPENED: WorldCell<SetsNotOpened> = WorldCell::new();

/// Why the set of the library `d` declares failed to open in `w`, when devlib tried and it did.
pub(crate) fn why_set_not_opened(w: &impl World, d: &Declaration) -> Option<SetFailure> {
    let failed = w.install(&SETS_NOT_OPENED, Mutex::new(Vec::new()));
    let failed = failed.lock().unwrap_or_else(PoisonError::into_inner);
    failed
        .iter()
        .find(|(name, _)| *name == d.name)
        .map(|(_, why)| why.clone())
}

/// The optional member of `d`'s set that `absent` names, unless it was left out already.
fn optional_need(
    d: &Declaration,
    absent: &CStr,
    left_out: &[&'static CStr],
) -> Option<&'static CStr> {
    let need: &Need = d.needs.iter().find(|n| n.name == absent)?;
    (need.optional && !left_out.contains(&need.name)).then_some(need.name)
}

/// Opens the library's set: its sonames and the files they need, as one,
/// local to devlib; then each soname's own handle, asked of the link map. An optional member
/// found nowhere is left out, and the set opened again without it. Returns the copies and the
/// members left out.
fn opened_set(
    w: &impl World,
    d: &Declaration,
    ours: &mut Vec<Object>,
) -> Result<(Vec<Located>, Box<[&'static CStr]>), LoadError> {
    let l = w.loader();
    // Which needed files are in the process before the set is opened: those are some other
    // party's, or an earlier open's, and this open brings none of them. (A soname is there
    // only as devlib's own copy, which another library's set brought.) A set that fails
    // leaves nothing loaded that was not there, so one look serves every try.
    let there_before: Vec<&'static CStr> = d
        .needs
        .iter()
        .map(|n| n.name)
        .filter(|name| dl::mapped(l, name).is_some())
        .collect();
    let mut left_out: Vec<&'static CStr> = Vec::new();
    loop {
        let sonames = d.sonames.iter().map(|s| s.name);
        let needs = d.needs.iter().map(|n| n.name);
        let members: Vec<&CStr> = sonames
            .chain(needs.filter(|n| !left_out.contains(n)))
            .collect();
        let why = match dl::open_set(l, &members) {
            Ok(_) => break,
            Err(why) => why,
        };
        if let LoadFailure::Absent { soname, .. } = &why
            && let Some(optional) = optional_need(d, soname, &left_out)
        {
            // A failed set left nothing loaded, so the next try starts from the same process.
            left_out.push(optional);
            continue;
        }
        let failed = w.install(&SETS_NOT_OPENED, Mutex::new(Vec::new()));
        let mut failed = failed.lock().unwrap_or_else(PoisonError::into_inner);
        if !failed.iter().any(|(name, _)| *name == d.name) {
            failed.push((d.name, SetFailure { why, left_out }));
        }
        return Err(absent(d));
    }
    // A member of an open set is in the process (`Loader`'s coherence rule 9), so each
    // soname's own handle is a lookup that loads nothing: a row resolves through the handle of
    // the file that exports it, never through the set's.
    let copies = d
        .sonames
        .iter()
        .map(|soname| {
            let (handle, object) = mapped(l, soname.name).ok_or(mismatch(d, text(soname.name)))?;
            Ok(Located {
                handle,
                object,
                place: Place::Opened,
            })
        })
        .collect::<Result<Vec<Located>, LoadError>>()?;
    // What this open loaded is devlib's own copy from here on, for a library that declares
    // one of those files (`OURS`): the sonames, and each needed file that was not in the
    // process before and is now, by the object the loader has for it. Never a file that was
    // there already, and never one that was left out.
    let needed = d
        .needs
        .iter()
        .map(|n| n.name)
        .filter(|name| !there_before.contains(name) && !left_out.contains(name))
        .filter_map(|name| mapped(l, name).map(|(_, object)| object));
    ours.extend(copies.iter().map(|copy| copy.object).chain(needed));
    Ok((copies, left_out.into_boxed_slice()))
}

/// The objects devlib's own opens loaded into this process, a file alone or a set: devlib's
/// own copies, for a later bind that finds one of them in the process. By object, so a file
/// of the same name that anything else loaded is not among them, and an object of another
/// world's loader is never taken for one of this world's (a loader's objects carry its
/// identity).
///
/// Kept per process and not per world: what a `dlopen` loaded is in the link map of every
/// world of the process, so every world gets the same answer about it. The lock is held for
/// the whole of a library's lookups and opens, so no bind sees a file in the process that an
/// open of devlib's loaded and has not yet recorded.
///
/// So the lock is held across `dlopen`, and two things follow that nothing here prevents: a
/// `fork` made by another thread during a bind leaves the child with the lock held, where its
/// first bind waits for ever; and a world's hook that binds a library from inside an open
/// waits on its own thread's lock.
static OURS: Mutex<Vec<Object>> = Mutex::new(Vec::new());

/// Finds every soname's copy, all or none: for each, the link map
/// asked by soname and the process asked for the soname's own witness. Beside the copies, the
/// optional members of the library's set that were left out when devlib opened it.
fn locate(
    w: &impl World,
    d: &Declaration,
) -> Result<(Vec<Located>, Box<[&'static CStr]>), LoadError> {
    let l = w.loader();
    // Every soname's two lookups first, all of them, and only then any open: a
    // refusal in the lookups leaves nothing opened. The opens come after, in order, and one that
    // fails leaves the sonames opened before it open, as every library devlib opens stays.
    let mut found: Vec<Option<Located>> = Vec::with_capacity(d.sonames.len());
    // Taken before the first lookup and held to the end: a file another thread's bind is
    // opening is then either not in the process yet, or in it and recorded.
    let mut ours = OURS.lock().unwrap_or_else(PoisonError::into_inner);
    for (i, soname) in d.sonames.iter().enumerate() {
        let witness = d.witness(i).ok_or(mismatch(d, None))?;
        let misplaced = mismatch(d, text(witness));
        let in_map = mapped(l, soname.name);
        let witness_at = dl::sym(l, Scope::Process, witness);
        let visible = witness_at.and_then(|p| dl::object_at(l, p));
        // A non-PIE executable that takes the witness's address answers its canonical PLT entry,
        // an undefined symbol of its own: that is no copy, and the mapped one is the library.
        let plt_stub =
            |v: Object| executable(l).1 == v && witness_at.is_some_and(|p| dl::undefined_at(l, p));
        let copy = match (in_map, visible) {
            (Some((handle, object)), Some(v)) if v == object || plt_stub(v) => Some(Located {
                handle,
                object,
                place: Place::Mapped,
            }),
            // A shared copy in the link map and the witness found in another object: two copies,
            // or a shadow over the one.
            (Some(_), Some(_)) => return Err(misplaced),
            (Some((handle, object)), None) => Some(Located {
                handle,
                object,
                place: Place::Mapped,
            }),
            (None, Some(v)) => {
                let (handle, object) = executable(l);
                // Only the executable's own export is a static copy: a witness found in any
                // other object (a preload, or the library embedded in another shared object) is
                // not the library.
                if v != object {
                    return Err(misplaced);
                }
                // A static export carries no symbol version node, so a library resolved by node
                // cannot be used from it.
                if d.by_node() {
                    return Err(misplaced);
                }
                // Nor can a library whose release is pinned to its sonames: a copy in the
                // executable has no soname, so nothing says which release it is.
                if d.pinned() {
                    return Err(misplaced);
                }
                Some(Located {
                    handle,
                    object,
                    place: Place::Static,
                })
            }
            (None, None) => None,
        };
        found.push(copy);
    }
    // A shared copy that an open of devlib's loaded, for this library in another world or as a
    // file of another library's, is no third party's: it is a file devlib opened, and the
    // sonames beside it may still be opened.
    for copy in &mut found {
        if let Some(copy) = copy
            && copy.place == Place::Mapped
            && ours.contains(&copy.object)
        {
            copy.place = Place::Opened;
        }
    }
    // One library, one kind of copy: some found in place and some still to open would be two
    // origins (a static copy beside a shared one, or a process copy beside devlib's), so the
    // library is refused before anything is opened, naming the first soname found in place.
    let theirs = |c: &&Option<Located>| c.as_ref().is_some_and(|c| c.place != Place::Opened);
    let in_place = found.iter().filter(theirs).count();
    if in_place != 0 && in_place != found.len() {
        let first = d.sonames.iter().zip(&found).find(|(_, c)| theirs(c));
        return Err(mismatch(d, first.and_then(|(s, _)| text(s.name))));
    }
    // A library whose files do not load alone is opened as one set when none of them is in the
    // process; a declaration without `needs` opens each soname alone, as before. A soname that
    // is in the process as devlib's own copy came with another library's set, which brought
    // that library's needs and not this one's: while a file this library must have is not in
    // the process, its set is opened too. The loader takes the files that are there as they
    // are and loads the rest, or the library is refused as any set that does not open.
    let unmet = |n: &Need| !n.optional && dl::mapped(l, n.name).is_none();
    if !d.needs.is_empty() && (found.iter().all(Option::is_none) || d.needs.iter().any(unmet)) {
        return opened_set(w, d, &mut ours);
    }
    let copies = d
        .sonames
        .iter()
        .zip(found)
        .map(|(soname, copy)| copy.map_or_else(|| opened(w, d, soname.name, &mut ours), Ok))
        .collect::<Result<Vec<Located>, LoadError>>()?;
    // Every object static, or none static and one origin; a refusal names the first soname
    // that differs from the first one's.
    let first = copies[0].place;
    let differs = d.sonames.iter().zip(&copies).find(|(_, c)| {
        (c.place == Place::Static) != (first == Place::Static) || c.place.origin() != first.origin()
    });
    if let Some((soname, _)) = differs {
        return Err(mismatch(d, text(soname.name)));
    }
    Ok((copies, Box::default()))
}

/// A reader's or a getter's refusal, with the library's name filled in.
pub(crate) fn named(d: &Declaration, e: LoadError) -> LoadError {
    match e {
        LoadError::Mismatch {
            found,
            expected,
            symbol,
            ..
        } => LoadError::Mismatch {
            library: d.name,
            found,
            expected,
            symbol,
        },
        LoadError::NotOffered { symbol, .. } => LoadError::NotOffered {
            library: d.name,
            symbol,
        },
        LoadError::DriverTooOld {
            found,
            required,
            capability,
            consumer,
            ..
        } => LoadError::DriverTooOld {
            library: d.name,
            found,
            required,
            capability,
            consumer,
        },
        LoadError::CallFailed {
            entry, code, name, ..
        } => LoadError::CallFailed {
            library: d.name,
            entry,
            code,
            name,
        },
        LoadError::NotYet { .. } => LoadError::NotYet { library: d.name },
        LoadError::OtherLoader { .. } => LoadError::OtherLoader { library: d.name },
    }
}

/// Looks up one version function in one copy: `None` when the copy lacks it, `Mismatch` when
/// the process answers with another object's.
fn version_function(
    l: &impl Loader,
    d: &Declaration,
    copy: Located,
    symbol: &'static CStr,
) -> Result<Option<NonNull<c_void>>, LoadError> {
    let Some(f) = dl::sym(l, Scope::In(copy.handle), symbol) else {
        return Ok(None);
    };
    // A version function from another object would vouch for a library it is not.
    if dl::object_at(l, f) != Some(copy.object) {
        return Err(mismatch(d, text(symbol)));
    }
    Ok(Some(f))
}

/// Reads one version function in one copy, as version source `which`: the unread version when
/// the copy lacks it.
fn read_function<L: Library, W: World>(
    w: &W,
    copy: Located,
    symbol: &'static CStr,
    which: usize,
) -> Result<Version, LoadError> {
    let d = L::DECL;
    let Some(f) = version_function(w.loader(), d, copy, symbol)? else {
        return Ok(Version::unknown());
    };
    // SAFETY: the loader answered `f` for the version function the declaration names as source
    // `which`, so it is that name's real definition, at the type and ABI the library declares,
    // and live (`Loader`'s `# Safety`). The declaration pairs the name with the reader for that
    // signature.
    unread_if_reported(d, unsafe { L::read_version(w, which, &[f]) })
}

/// A reader's answer, with the library's name in its refusal. A report-only library is found or
/// absent and never refused, so its reader's refusal is the unread version.
fn unread_if_reported(
    d: &Declaration,
    read: Result<Version, LoadError>,
) -> Result<Version, LoadError> {
    match read {
        Err(_) if matches!(d.compare, Comparison::Report) => Ok(Version::unknown()),
        other => other.map_err(|e| named(d, e)),
    }
}

/// Reads two version functions in one copy, together: the unread version when the copy lacks
/// either.
fn read_pair<L: Library, W: World>(
    w: &W,
    copy: Located,
    symbols: [&'static CStr; 2],
) -> Result<Version, LoadError> {
    let (d, l) = (L::DECL, w.loader());
    let (Some(a), Some(b)) = (
        version_function(l, d, copy, symbols[0])?,
        version_function(l, d, copy, symbols[1])?,
    ) else {
        return Ok(Version::unknown());
    };
    // SAFETY: the loader answered both for the version functions the declaration names, so
    // each is that name's real definition, at its declared type and ABI, and live (`Loader`'s
    // `# Safety`), in the order the declaration's reader takes them.
    unread_if_reported(d, unsafe { L::read_version(w, 0, &[a, b]) })
}

/// The version and, for a declaration that reads one, the release beside it (or its reader's
/// refusal).
type Readings = (Version, Option<Result<Version, LoadError>>);

/// Reads the version through the first soname's copy. An absent version function reads as the
/// unread version.
fn read<L: Library, W: World>(w: &W, first: Located) -> Result<Readings, LoadError> {
    let (d, l) = (L::DECL, w.loader());
    match d.version {
        Source::Function { symbol, .. } => Ok((read_function::<L, W>(w, first, symbol, 0)?, None)),
        Source::Pair { symbols, .. } => Ok((read_pair::<L, W>(w, first, symbols)?, None)),
        Source::Node { nodes, release } => {
            let here = Scope::In(first.handle);
            for node in nodes.iter().rev() {
                let name = CString::new(node.node).map_err(|_| mismatch(d, None))?;
                let Some(w) = dl::vsym(l, here, node.witness, &name) else {
                    continue;
                };
                if dl::object_at(l, w) != Some(first.object) {
                    return Err(mismatch(d, text(node.witness)));
                }
                let release = release.map(|r| r.read(l, w).map_err(|e| named(d, e)));
                return Ok((Version::node(node.node), release));
            }
            Ok((Version::unknown(), None))
        }
        // Named by the declaration: nothing is looked up and nothing is called.
        Source::Pinned { release } => Ok((release, None)),
    }
}

/// The reading a row compares against: the release for a release row of a declaration that
/// reads one beside its nodes (or the release reader's refusal), else the version.
pub(super) fn reading(
    version: Version,
    release: Option<Result<Version, LoadError>>,
    required: Version,
) -> Result<Version, LoadError> {
    match release {
        Some(r) if Version::release("0").same_shape(required) => r,
        _ => Ok(version),
    }
}

/// Whether `found` meets `required` under the declaration's comparison: within a `Line`, only
/// (major, minor) compare.
pub(crate) fn meets(d: &Declaration, found: Version, required: Version) -> bool {
    match (d.compare, found.line(), required.line()) {
        (Comparison::Line { .. }, Some(f), Some(r)) => !found.is_unknown() && f >= r,
        _ => found.meets(required),
    }
}

pub(super) const fn too_old(d: &Declaration, row: &Requirement, found: Version) -> LoadError {
    LoadError::DriverTooOld {
        library: d.name,
        found,
        required: row.required,
        capability: row.capability,
        consumer: row.consumer,
    }
}

/// The highest row of one shape: the first such, on a tie.
pub(crate) fn highest<'a>(
    rows: impl Iterator<Item = &'a Requirement>,
    shape: Version,
) -> Option<&'a Requirement> {
    rows.filter(|r| r.required.same_shape(shape))
        .fold(None, |best: Option<&Requirement>, r| match best {
            Some(b) if !r.required.meets(b.required) || r.required == b.required => Some(b),
            _ => Some(r),
        })
}

/// Folds the union of rows for the library and checks a version once against it: the row that sets
/// the floor of the version's shape, or the refusal.
fn check(
    d: &Declaration,
    version: Version,
    release: Option<Result<Version, LoadError>>,
) -> Result<Option<&'static Requirement>, LoadError> {
    let union: Vec<&'static Requirement> = rows::union_of(d.name).collect();
    let shape = d.shape();
    let floor = highest(union.iter().copied(), shape);
    if matches!(d.compare, Comparison::Report) {
        return Ok(floor);
    }
    if version.is_unknown() {
        // An absent version function means an older library: the declaration's own row for the
        // function names the upgrade; without one, the floor does; and for a
        // node library that found no node and has only release rows, the release floor.
        let row = highest(d.rows.iter(), shape)
            .or(floor)
            .or_else(|| highest(union.iter().copied(), Version::release("0")));
        return Err(match row {
            Some(row) => too_old(d, row, version),
            None => LoadError::NotOffered {
                library: d.name,
                symbol: d.probe().and_then(text),
            },
        });
    }
    // The floor of each shape, so a refusal names the row that sets it. Every other row is one
    // of these shapes (`check_row` refuses another at build time) and at or below its floor, and
    // a version that meets a floor meets every row below it (a `Line` compares (major, minor),
    // which the full order bounds). The one unordered shape, the digest, is `devlib`'s own,
    // read only by `ef_vi`, which is report-only and has no rows.
    let release_floor = release_reading(d)
        .then(|| highest(union.iter().copied(), Version::release("0")))
        .flatten();
    for row in floor.into_iter().chain(release_floor) {
        let found = reading(version, release, row.required)?;
        if !meets(d, found, row.required) {
            return Err(too_old(d, row, found));
        }
    }
    match d.compare {
        Comparison::Line { major, minor } if version.line() != Some((major, minor)) => {
            Err(LoadError::Mismatch {
                library: d.name,
                found: version,
                expected: Version::line_of(major, minor),
                symbol: None,
            })
        }
        Comparison::Match { expected } => {
            let expected = expected().map_err(|e| named(d, e))?;
            if version == expected {
                Ok(floor)
            } else {
                Err(LoadError::Mismatch {
                    library: d.name,
                    found: version,
                    expected,
                    symbol: None,
                })
            }
        }
        _ => Ok(floor),
    }
}
