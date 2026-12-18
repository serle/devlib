//! Table resolution over the fixture libraries: all or none, by name, by node, and
//! through a getter at each table's own version; and the guard over a table's own rows.
//! Rows a test places in `devlib_rows` are its tables' rows, as the expansion places
//! them; rows it keeps out of the section are rows the fold never saw.

use core::ffi::{c_int, c_void};
use core::sync::atomic::{AtomicBool, Ordering};
use worldports::{World, WorldCell};

use worldports_host::Host;

use devlib::__private::fixtures::{self as fx, harness};
use devlib::__private::{TableRecord, resolved, rows_incomplete, table_version};
use devlib::{Library, LoadError, Requirement, Version};

/// Resolves a table over `L` with `rows` at `at`, as the expansion does: its flag set on success.
fn table<L: Library>(
    rows: &'static [Requirement],
    at: Option<Version>,
    entries: &[(&'static str, &[&'static str])],
) -> (
    Result<Vec<*const c_void>, LoadError>,
    &'static WorldCell<AtomicBool>,
) {
    let flag: &'static WorldCell<AtomicBool> = Box::leak(Box::new(WorldCell::new()));
    let r = harness::resolve::<L>(&Host, rows, at, entries, flag);
    (r, flag)
}

/// Whether a table's flag is set in `Host`.
fn set(flag: &'static WorldCell<AtomicBool>) -> bool {
    Host.install(flag, AtomicBool::new(false))
        .load(Ordering::Acquire)
}

fn call(addr: *const c_void) -> c_int {
    // SAFETY: the fixture entries called through here are `int f(void)`.
    let f = unsafe { harness::entry::<unsafe extern "C" fn() -> c_int>(addr) };
    // SAFETY: they take no argument.
    unsafe { f() }
}

const fn row(library: &'static str, capability: &'static str, required: Version) -> Requirement {
    Requirement {
        library,
        capability,
        consumer: "tables",
        required,
    }
}

#[test]
fn a_missing_entry_is_not_offered_and_nothing_resolves() {
    let (r, flag) = table::<fx::FxTick>(&[], None, &[("fxtick", &[]), ("fxtick_nope", &[])]);
    assert_eq!(
        r.err(),
        Some(LoadError::NotOffered {
            library: "FxTick",
            symbol: Some("fxtick_nope")
        })
    );
    assert!(!set(flag), "all or none");
    let (r, flag) = table::<fx::FxTick>(&[], None, &[("fxtick_count", &[])]);
    assert_eq!(r.map(|e| e.len()), Ok(1));
    assert!(set(flag));
}

#[test]
fn entries_resolve_by_their_node() {
    let (r, _) = table::<fx::FxNode>(
        &[],
        None,
        &[
            ("fxnode_a", &["FXNODE_1.1"]),
            ("fxnode_a", &["FXNODE_1.12"]),
            ("fxnode_b", &["FXNODE_1.9"]),
        ],
    );
    let e = r.expect("every entry at its node");
    assert_eq!(
        [call(e[0]), call(e[1]), call(e[2])],
        [1, 12, 9],
        "the old form at its node, the new at its own"
    );
    let (r, _) = table::<fx::FxNode>(&[], None, &[("fxnode_c", &["FXNODE_1.9"])]);
    assert_eq!(
        r.err(),
        Some(LoadError::NotOffered {
            library: "FxNode",
            symbol: Some("fxnode_c")
        }),
        "fxnode_c is defined at FXNODE_1.12 only"
    );
    let (r, _) = table::<fx::FxNode>(&[], None, &[("fxnode_b", &[])]);
    assert!(
        matches!(r, Err(LoadError::NotOffered { .. })),
        "an entry without its node is never looked up by name"
    );
}

const DECL_GETTER: &devlib::__private::Declaration =
    devlib::__private::declaration::<fx::FxGetter>();

static RESOLVED_OLD: WorldCell<AtomicBool> = WorldCell::new();
#[used]
#[unsafe(link_section = "devlib_tables")]
static RECORD_OLD: TableRecord = TableRecord {
    library: "FxGetter",
    consumer: "old-consumer",
    resolved: &RESOLVED_OLD,
};

#[used]
#[unsafe(link_section = "devlib_rows")]
static ROWS_OLD: [Requirement; 1] = [row("FxGetter", "fx:ctx-v1", Version::number(100))];
#[used]
#[unsafe(link_section = "devlib_rows")]
static ROWS_NEW: [Requirement; 1] = [row("FxGetter", "fx:ctx-v2", Version::number(200))];

#[test]
fn a_getter_resolves_each_table_at_its_own_version() {
    if !harness::isolated("a_getter_resolves_each_table_at_its_own_version", &[]) {
        return;
    }
    let at_old = table_version(DECL_GETTER, &[ROWS_OLD[0].required]);
    let at_new = table_version(DECL_GETTER, &[ROWS_NEW[0].required]);
    assert_eq!(
        (at_old, at_new),
        (Some(Version::number(100)), Some(Version::number(200)))
    );

    let flag = &RESOLVED_OLD;
    let old =
        harness::resolve::<fx::FxGetter>(&Host, &ROWS_OLD, at_old, &[("fxgpa_ctx", &[])], flag)
            .expect("resolves at 100");
    let (new, _) = table::<fx::FxGetter>(&ROWS_NEW, at_new, &[("fxgpa_ctx", &[])]);
    let new = new.expect("resolves at 200");
    // The union's floor is the newer table's row, and the older table still gets its own form.
    let floor = fx::FxGetter::open_by(&Host, harness::soon(&Host))
        .expect("bound")
        .floor()
        .expect("rows are linked");
    assert_eq!(
        (floor.capability, floor.required),
        ("fx:ctx-v2", Version::number(200))
    );
    assert_eq!(
        call(old[0]),
        1,
        "the form a table written against 100 declares"
    );
    // SAFETY: at 200, `fxgpa_ctx` is `int fxgpa_ctx_v2(int)`.
    let ctx2 = unsafe { harness::entry::<unsafe extern "C" fn(c_int) -> c_int>(new[0]) };
    // SAFETY: it takes one int.
    assert_eq!(unsafe { ctx2(5) }, 7);
    assert_eq!(resolved::<fx::FxGetter>(&Host), ["old-consumer"]);
    assert!(
        !rows_incomplete::<fx::FxGetter>(&Host),
        "both tables' rows were in the union"
    );

    // A getter table with no version to resolve at is refused, never resolved at the host's.
    let (r, _) = table::<fx::FxGetter>(&[], None, &[("fxgpa_ctx", &[])]);
    assert!(matches!(
        r,
        Err(LoadError::Mismatch {
            library: "FxGetter",
            symbol: None,
            ..
        })
    ));
}

static UNSEEN_MET: [Requirement; 1] = [row("FxTick", "tick:met", Version::number(10100))];
static UNSEEN_UNMET: [Requirement; 1] = [row("FxTick", "tick:unmet", Version::number(10300))];
#[used]
#[unsafe(link_section = "devlib_rows")]
static SEEN: [Requirement; 1] = [row("FxRelease", "release:seen", Version::release("1.2.0"))];

#[test]
fn a_row_the_fold_never_saw_is_guarded_and_marks_the_union_incomplete() {
    if !harness::isolated(
        "a_row_the_fold_never_saw_is_guarded_and_marks_the_union_incomplete",
        &[],
    ) {
        return;
    }
    let (r, _) = table::<fx::FxRelease>(&SEEN, None, &[("fxtick", &[])]);
    assert!(r.is_ok());
    assert!(
        !rows_incomplete::<fx::FxRelease>(&Host),
        "a row in the section was folded"
    );

    let (r, _) = table::<fx::FxTick>(&UNSEEN_MET, None, &[("fxtick", &[])]);
    assert!(r.is_ok(), "a met row is accepted");
    assert!(
        rows_incomplete::<fx::FxTick>(&Host),
        "and the union is marked incomplete"
    );
    let (r, _) = table::<fx::FxTick>(&UNSEEN_UNMET, None, &[("fxtick", &[])]);
    assert_eq!(
        r.err(),
        Some(LoadError::DriverTooOld {
            library: "FxTick",
            found: Version::number(10200),
            required: Version::number(10300),
            capability: "tick:unmet",
            consumer: "tables",
        }),
        "a row seen after the bind and unmet is refused, never accepted"
    );
    assert!(
        fx::FxTick::open_by(&Host, harness::soon(&Host)).is_ok(),
        "the binding itself stands"
    );
}

#[used]
#[unsafe(link_section = "devlib_rows")]
static NODE_ROWS: [Requirement; 2] = [
    row("FxNode", "node:b", Version::node("FXNODE_1.9")),
    row("FxNode", "node:release", Version::release("20")),
];
static NODE_UNSEEN: [Requirement; 4] = [
    row("FxNode", "node:c", Version::node("FXNODE_1.12")),
    row("FxNode", "node:release-27", Version::release("27")),
    row("FxNode", "node:release-28", Version::release("28")),
    row("FxNodeAhead", "node:d", Version::node("FXNODE_1.20")),
];

#[test]
fn a_release_read_beside_the_nodes_meets_the_release_rows() {
    let b = fx::FxNode::open_by(&Host, harness::soon(&Host))
        .expect("FXNODE_1.12 and release 27 meet the union");
    assert_eq!(b.version(), Version::node("FXNODE_1.12"));
    let floor = b.floor().expect("rows are linked");
    assert_eq!(
        floor.required,
        Version::node("FXNODE_1.9"),
        "the floor of the version's shape"
    );
    let entries: &[(&str, &[&str])] = &[("fxnode_c", &["FXNODE_1.12"])];
    let (r, _) = table::<fx::FxNode>(&NODE_UNSEEN[..2], None, entries);
    assert!(r.is_ok(), "FXNODE_1.12 and release 27 are met");
    let (r, _) = table::<fx::FxNode>(&NODE_UNSEEN[2..3], None, entries);
    assert_eq!(
        r.err(),
        Some(LoadError::DriverTooOld {
            library: "FxNode",
            found: Version::release("27"),
            required: Version::release("28"),
            capability: "node:release-28",
            consumer: "tables",
        }),
        "a release row compares against the release reading"
    );
    let (r, _) =
        table::<fx::FxNodeAhead>(&NODE_UNSEEN[3..], None, &[("fxnode_c", &["FXNODE_1.12"])]);
    assert_eq!(
        r.err(),
        Some(LoadError::DriverTooOld {
            library: "FxNodeAhead",
            found: Version::node("FXNODE_1.12"),
            required: Version::node("FXNODE_1.20"),
            capability: "node:d",
            consumer: "tables",
        })
    );
}

/// The release is read from the object's real file name even when the loader found it through a
/// relative `LD_LIBRARY_PATH` entry and the process has since changed directory: the loader's
/// recorded path is relative, and only the kernel's path for the mapping is not. The entry climbs
/// out of the working directory with `..` where it must, so the fixtures may sit anywhere (an
/// outside `CARGO_TARGET_DIR`).
#[test]
fn a_release_is_read_after_a_chdir_from_a_relative_library_path() {
    let real = |p: &std::path::Path| std::fs::canonicalize(p).expect("an existing directory");
    let cwd = real(&std::env::current_dir().expect("a working directory"));
    let fixtures = real(harness::dir());
    let shared = cwd
        .components()
        .zip(fixtures.components())
        .take_while(|(a, b)| a == b)
        .count();
    let up = cwd.components().count() - shared;
    let relative: std::path::PathBuf = std::iter::repeat_n(std::path::Component::ParentDir, up)
        .chain(fixtures.components().skip(shared))
        .collect();
    assert!(relative.is_relative() && !relative.as_os_str().is_empty());
    let relative = relative.to_str().expect("UTF-8 path").to_owned();
    let test = "a_release_is_read_after_a_chdir_from_a_relative_library_path";
    if !harness::isolated(test, &[("LD_LIBRARY_PATH", &relative)]) {
        return;
    }
    assert!(
        harness::load(&Host, c"libfxnode.so.1", false),
        "found through the relative entry"
    );
    std::env::set_current_dir("/").expect("chdir");
    let b = fx::FxNode::open_by(&Host, harness::soon(&Host))
        .expect("release 27 is read, and meets the release row");
    assert_eq!(b.version(), Version::node("FXNODE_1.12"));
}

/// The release is read however long the loader's origin is. A relative `LD_LIBRARY_PATH` entry
/// under a deep working directory gives the loader an origin (the directory joined to the entry)
/// longer than `PATH_MAX`, though every path the loader opened was shorter (the CODE8 probe's was
/// 4,474 bytes). Safe `open()` reads it with no fixed-size buffer.
#[test]
fn a_release_is_read_when_the_loaders_origin_is_longer_than_path_max() {
    let component = "r".repeat(200);
    let mut relative = [component.as_str(); 10].join("/");
    relative.push_str("/lib");
    let test = "a_release_is_read_when_the_loaders_origin_is_longer_than_path_max";
    if !harness::isolated(test, &[("LD_LIBRARY_PATH", &relative)]) {
        return;
    }
    // A working directory about 3,000 bytes deep, made one component at a time, so no path the
    // kernel is given reaches `PATH_MAX`; the entry's directories under it, and its last
    // component a link to the fixtures.
    let base = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("long-origin-{}", std::process::id()));
    std::fs::create_dir_all(&base).expect("mkdir");
    std::env::set_current_dir(&base).expect("chdir");
    let deep = "d".repeat(200);
    while std::env::current_dir().expect("cwd").as_os_str().len() < 3000 {
        std::fs::create_dir(&deep).expect("mkdir");
        std::env::set_current_dir(&deep).expect("chdir");
    }
    let (dirs, _) = relative.rsplit_once('/').expect("a directory and a link");
    std::fs::create_dir_all(dirs).expect("mkdir");
    std::os::unix::fs::symlink(harness::dir(), &relative).expect("symlink");
    let cwd = std::env::current_dir().expect("cwd").as_os_str().len();
    assert!(
        cwd + 1 + relative.len() > libc::PATH_MAX as usize,
        "an origin past PATH_MAX"
    );
    assert!(
        harness::load(&Host, c"libfxnode.so.1", false),
        "found through the relative entry"
    );
    let b = fx::FxNode::open_by(&Host, harness::soon(&Host))
        .expect("release 27 is read, and meets the release row");
    assert_eq!(b.version(), Version::node("FXNODE_1.12"));
    std::env::set_current_dir("/").expect("chdir");
    std::fs::remove_dir_all(&base).expect("the scratch tree is removed");
}

static NO_RELEASE_ROWS: [Requirement; 2] = [
    row("FxNodeNoRelease", "node:b", Version::node("FXNODE_1.9")),
    row("FxNodeNoRelease", "node:release", Version::release("20")),
];

#[test]
fn a_release_that_does_not_parse_fails_only_release_rows() {
    // libfxnode2.so.1 carries no release in its file name: node rows still pass, and a release
    // row is refused Mismatch, never met.
    let b = fx::FxNodeNoRelease::open_by(&Host, harness::soon(&Host)).expect("the nodes bind");
    assert_eq!(b.version(), Version::node("FXNODE_1.12"));
    let entries: &[(&str, &[&str])] = &[("fxnode_b", &["FXNODE_1.9"])];
    let (r, _) = table::<fx::FxNodeNoRelease>(&NO_RELEASE_ROWS[..1], None, entries);
    assert_eq!(r.map(|e| e.len()), Ok(1), "every entry, never fewer");
    let (r, _) = table::<fx::FxNodeNoRelease>(&NO_RELEASE_ROWS[1..], None, entries);
    assert!(matches!(
        r,
        Err(LoadError::Mismatch {
            library: "FxNodeNoRelease",
            symbol: None,
            ..
        })
    ));
}
