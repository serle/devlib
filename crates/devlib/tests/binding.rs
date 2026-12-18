//! Binding a library against the shared fixture libraries: one binding per process,
//! the link-map lookup and the probe both asked, every soname all or none, each reader and each
//! comparison. Every test that loads a library runs in a process of its own.

use core::ffi::{c_int, c_void};
use core::sync::atomic::AtomicBool;
use worldports::WorldCell;

use worldports_host::Host;

use devlib::__private::fixtures::{self as fx, harness};

use devlib::{Library, LoadError, Origin, Requirement, Version};

/// A consumer row above `FxOld`'s own, so a refusal that names the floor is told apart from one
/// that names the declaration's row.
#[used]
#[unsafe(link_section = "devlib_rows")]
static FXOLD_ROWS: [Requirement; 1] = [Requirement {
    library: "FxOld",
    capability: "fxold:newer",
    consumer: "binding-test",
    required: Version::number(30000),
}];

/// Two release rows over a node library that finds no node, the lower linked first.
#[used]
#[unsafe(link_section = "devlib_rows")]
static FXNODE_UNREAD_ROWS: [Requirement; 2] = [
    Requirement {
        library: "FxNodeUnread",
        capability: "fxnode:old-release",
        consumer: "binding-test",
        required: Version::release("20"),
    },
    Requirement {
        library: "FxNodeUnread",
        capability: "fxnode:new-release",
        consumer: "binding-test",
        required: Version::release("27"),
    },
];

/// Resolves `entries` over `L` as a table with no rows would.
fn table<L: Library>(
    entries: &[(&'static str, &[&'static str])],
) -> Result<Vec<*const c_void>, LoadError> {
    let flag: &'static WorldCell<AtomicBool> = Box::leak(Box::new(WorldCell::new()));
    harness::resolve::<L>(&Host, &[], None, entries, flag)
}

/// Calls an `int f(void)` entry.
fn call(addr: *const c_void) -> c_int {
    // SAFETY: every fixture entry called here is `int f(void)`.
    let f = unsafe { harness::entry::<unsafe extern "C" fn() -> c_int>(addr) };
    // SAFETY: the fixture functions take no argument and touch only their own counter.
    unsafe { f() }
}

#[test]
fn a_library_is_bound_once_and_every_caller_shares_its_one_copy() {
    if !harness::isolated(
        "a_library_is_bound_once_and_every_caller_shares_its_one_copy",
        &[],
    ) {
        return;
    }
    let a = fx::FxTick::open_by(&Host, harness::soon(&Host)).expect("libfxtick.so.1 binds");
    let b = fx::FxTick::open_by(&Host, harness::soon(&Host)).expect("the same binding");
    assert!(std::ptr::eq(a, b), "one binding per process");
    assert_eq!(a.origin(), Origin::Opened);
    assert_eq!(a.version(), Version::number(10200));
    assert_eq!(a.floor(), None, "no row names FxTick in this binary");

    // A second declaration over the same soname finds devlib's copy in the link map: no second
    // copy, and the one there is the one devlib opened.
    let other = fx::FxRelease::open_by(&Host, harness::soon(&Host)).expect("binds");
    assert_eq!(other.origin(), Origin::Opened);

    let tick = table::<fx::FxTick>(&[("fxtick", &[])]).expect("resolves")[0];
    let count = table::<fx::FxRelease>(&[("fxtick_count", &[])]).expect("resolves")[0];
    assert_eq!(call(tick), 1);
    assert_eq!(call(tick), 2);
    assert_eq!(call(count), 2, "both bindings reach one counter: one copy");
}

#[test]
fn a_copy_loaded_by_its_real_path_is_found_by_soname_and_accepted() {
    if !harness::isolated(
        "a_copy_loaded_by_its_real_path_is_found_by_soname_and_accepted",
        &[],
    ) {
        return;
    }
    // A third party loads the library by its real file name: the
    // loader records that path, so a name compare would refuse the copy; the link map does not.
    assert!(harness::load(
        &Host,
        &harness::path("libfxtick.so.1.2.0"),
        false
    ));
    let b =
        fx::FxTick::open_by(&Host, harness::soon(&Host)).expect("found by soname in the link map");
    assert_eq!(b.origin(), Origin::InProcess);
    assert_eq!(b.version(), Version::number(10200));
    let count = harness::symbol_in(&Host, c"libfxtick.so.1", c"fxtick_count")
        .expect("the third party's copy");
    let tick = table::<fx::FxTick>(&[("fxtick", &[])]).expect("resolves")[0];
    assert_eq!(call(tick), 1);
    assert_eq!(call(count), 1, "the third party's copy is the bound one");
}

#[test]
fn an_absent_library_is_not_offered_and_the_refusal_is_kept() {
    let absent = LoadError::NotOffered {
        library: "FxAbsent",
        symbol: None,
    };
    assert_eq!(
        fx::FxAbsent::open_by(&Host, harness::soon(&Host)).err(),
        Some(absent)
    );
    assert_eq!(
        fx::FxAbsent::open_by(&Host, harness::soon(&Host)).err(),
        Some(absent),
        "the refusal is cached"
    );
    assert_eq!(
        table::<fx::FxAbsent>(&[("fxabsent", &[])]).err(),
        Some(absent)
    );
}

#[test]
fn a_library_of_two_objects_binds_both_or_neither() {
    if !harness::isolated("a_library_of_two_objects_binds_both_or_neither", &[]) {
        return;
    }
    let pair = fx::FxPair::open_by(&Host, harness::soon(&Host)).expect("both sonames bind");
    assert_eq!(pair.origin(), Origin::Opened);
    assert_eq!(pair.version(), Version::number(100));
    // Each entry from the object that defines it, both checked against the bound objects.
    let entries = table::<fx::FxPair>(&[("fxpair_a", &[]), ("fxpair_b", &[])]).expect("resolves");
    assert_eq!((call(entries[0]), call(entries[1])), (1, 2));
    // Over the same first object, which devlib itself opened, with a second soname to be
    // opened: one origin, so the second is tried, and no host has it. (A first object that
    // another party loaded is two origins, refused before any open: `tests/sets.rs`.)
    assert_eq!(
        fx::FxPairBroken::open_by(&Host, harness::soon(&Host)).err(),
        Some(LoadError::NotOffered {
            library: "FxPairBroken",
            symbol: None
        })
    );
}

/// A first object that another party loaded, with a second soname to be opened: two origins,
/// refused before any open.
#[test]
fn a_library_partly_in_the_process_by_another_party_is_refused_before_any_open() {
    if !harness::isolated(
        "a_library_partly_in_the_process_by_another_party_is_refused_before_any_open",
        &[],
    ) {
        return;
    }
    assert!(harness::load(&Host, c"libfxpair_a.so.1", false));
    assert!(matches!(
        fx::FxPairBroken::open_by(&Host, harness::soon(&Host)),
        Err(LoadError::Mismatch {
            library: "FxPairBroken",
            symbol: Some("libfxpair_a.so.1"),
            ..
        })
    ));
}

#[test]
fn a_missing_soname_refuses_the_library() {
    if !harness::isolated("a_missing_soname_refuses_the_library", &[]) {
        return;
    }
    assert_eq!(
        fx::FxPairBroken::open_by(&Host, harness::soon(&Host)).err(),
        Some(LoadError::NotOffered {
            library: "FxPairBroken",
            symbol: None
        }),
        "one missing soname refuses the library"
    );
    assert!(
        harness::mapped(&Host, c"libfxpair_a.so.1"),
        "a later soname's failed dlopen leaves the earlier one open, never dlclosed"
    );
}

#[test]
fn sonames_found_in_different_places_are_refused() {
    if !harness::isolated("sonames_found_in_different_places_are_refused", &[]) {
        return;
    }
    // The first soname is in the process already, the second would be opened by devlib.
    assert!(harness::load(&Host, c"libfxpair_a.so.1", false));
    assert!(matches!(
        fx::FxPair::open_by(&Host, harness::soon(&Host)),
        Err(LoadError::Mismatch {
            library: "FxPair",
            symbol: Some("libfxpair_a.so.1"),
            ..
        })
    ));
    assert!(
        !harness::mapped(&Host, c"libfxpair_b.so.1"),
        "refused before anything was opened"
    );
}

#[test]
fn a_later_sonames_refusal_leaves_the_earlier_ones_unopened() {
    if !harness::isolated(
        "a_later_sonames_refusal_leaves_the_earlier_ones_unopened",
        &[],
    ) {
        return;
    }
    // A shadow defines the second soname's witness, `fxpair_b`, in the global scope: the
    // second soname's lookup refuses. The first, absent from the process, would be opened, and
    // is not: every lookup runs before any open.
    assert!(harness::load(&Host, &harness::path("libfxshadow.so"), true));
    assert!(!harness::mapped(&Host, c"libfxpair_a.so.1"));
    assert!(matches!(
        fx::FxPair::open_by(&Host, harness::soon(&Host)),
        Err(LoadError::Mismatch {
            library: "FxPair",
            symbol: Some("fxpair_b"),
            ..
        })
    ));
    assert!(
        !harness::mapped(&Host, c"libfxpair_a.so.1"),
        "the first soname was never opened"
    );
    assert!(!harness::mapped(&Host, c"libfxpair_b.so.1"));
}

#[test]
fn an_absent_version_function_is_too_old_naming_the_declarations_row() {
    let e = fx::FxOld::open_by(&Host, harness::soon(&Host))
        .expect_err("libfxold.so.1 has no fxold_version");
    let LoadError::DriverTooOld {
        library: "FxOld",
        found,
        required,
        capability: "fxold:version-call",
        consumer: "devlib",
    } = e
    else {
        panic!("not the declaration's row, though a consumer's row sets a higher floor: {e:?}");
    };
    assert_eq!(required, Version::number(20000));
    assert!(
        found.partial_cmp(&required).is_none(),
        "the unread version meets no row"
    );
    assert_eq!(
        e.to_string(),
        "FxOld: found unknown, required 20000, set by fxold:version-call (devlib)"
    );
}

#[test]
fn two_version_functions_are_read_together_or_not_at_all() {
    let b =
        fx::FxMajorMinor::open_by(&Host, harness::soon(&Host)).expect("libfxtick.so.1 has both");
    assert_eq!(b.version(), Version::release("1.6"));
    let e = fx::FxMajorOnly::open_by(&Host, harness::soon(&Host))
        .expect_err("libfxold.so.1 has the major only");
    let LoadError::DriverTooOld {
        library: "FxMajorOnly",
        found,
        capability: "fxold:version-pair",
        consumer: "devlib",
        ..
    } = e
    else {
        panic!("not the declaration's row, though a consumer's row sets a higher floor: {e:?}");
    };
    assert!(
        found.partial_cmp(&Version::release("0.6")).is_none(),
        "half a pair reads nothing"
    );
}

#[test]
fn a_preloaded_version_function_is_refused() {
    let preload = harness::dir().join("libfxlie.so");
    let preload = preload.to_str().expect("UTF-8 path");
    if !harness::isolated(
        "a_preloaded_version_function_is_refused",
        &[("LD_PRELOAD", preload)],
    ) {
        return;
    }
    // A plain lookup would read the lie (99900); the probe finds it outside libfxtick's object.
    assert!(harness::global(&Host, c"fxtick_version"));
    assert!(matches!(
        fx::FxTick::open_by(&Host, harness::soon(&Host)),
        Err(LoadError::Mismatch {
            library: "FxTick",
            symbol: Some("fxtick_version"),
            ..
        })
    ));
    // With the real library in the link map too, the probe and the link map disagree.
    assert!(harness::load(&Host, c"libfxtick.so.1", false));
    assert!(matches!(
        fx::FxTickFloor::open_by(&Host, harness::soon(&Host)),
        Err(LoadError::Mismatch {
            library: "FxTickFloor",
            symbol: Some("fxtick_version"),
            ..
        })
    ));
    // A declaration probing a function the preload leaves alone binds the real copy in place.
    let release = fx::FxRelease::open_by(&Host, harness::soon(&Host))
        .expect("fxtick_release is not shadowed");
    assert_eq!(release.origin(), Origin::InProcess);
    assert_eq!(release.version(), Version::release("1.2.30"));
}

/// A version function found through the library's handle but defined by its dependency vouches
/// for another object: refused, naming it.
#[test]
fn a_version_function_a_dependency_defines_is_refused() {
    let r = fx::FxDepVersion::open_by(&Host, harness::soon(&Host)).map(|b| b.version());
    assert!(
        matches!(
            r,
            Err(LoadError::Mismatch {
                library: "FxDepVersion",
                symbol: Some("fxdep_version"),
                ..
            })
        ),
        "{r:?}"
    );
    assert!(
        harness::mapped(&Host, c"libfxdep_base.so.1"),
        "opened as libfxdep's dependency"
    );
}

/// A node's witness found through the library's handle but defined by its dependency is not the
/// library's node: refused, naming the witness, never read as `FXNDEP_1.1`.
#[test]
fn a_node_witness_a_dependency_defines_is_refused() {
    let r = fx::FxNodeDep::open_by(&Host, harness::soon(&Host)).map(|b| b.version());
    assert!(
        matches!(
            r,
            Err(LoadError::Mismatch {
                library: "FxNodeDep",
                symbol: Some("fxndep_b"),
                ..
            })
        ),
        "{r:?}"
    );
    assert!(
        harness::global_at_node(&Host, c"fxndep_b", c"FXNDEP_1.1")
            || harness::mapped(&Host, c"libfxndep_base.so.1")
    );
}

#[test]
fn each_reader_reads_its_shape() {
    if !harness::isolated("each_reader_reads_its_shape", &[]) {
        return;
    }
    let release = fx::FxRelease::open_by(&Host, harness::soon(&Host))
        .expect("binds")
        .version();
    assert_eq!(release, Version::release("1.2.30"));
    assert_eq!(
        release.to_string(),
        "1.2.0030",
        "the vendor's padding is kept"
    );
    assert_eq!(
        fx::FxTriple::open_by(&Host, harness::soon(&Host))
            .expect("binds")
            .version(),
        Version::release("1.2.3")
    );
    let glibc = fx::Glibc::open_by(&Host, harness::soon(&Host))
        .expect("libc.so.6 is always in the process");
    assert_eq!(glibc.origin(), Origin::InProcess);
    assert!(
        glibc.version() >= Version::release("2.34"),
        "{}",
        glibc.version()
    );
    let node = fx::FxNode::open_by(&Host, harness::soon(&Host)).expect("binds");
    assert_eq!(node.version(), Version::node("FXNODE_1.12"));
    assert_eq!(
        fx::FxNodeAhead::open_by(&Host, harness::soon(&Host))
            .expect("binds")
            .version(),
        Version::node("FXNODE_1.12"),
        "the newest listed node whose witness is defined"
    );
}

#[test]
fn each_comparison_refuses_what_it_should() {
    if !harness::isolated("each_comparison_refuses_what_it_should", &[]) {
        return;
    }
    assert!(
        fx::FxLine::open_by(&Host, harness::soon(&Host)).is_ok(),
        "1.2.0030 is in the line 1.2"
    );
    assert_eq!(
        fx::FxLineOther::open_by(&Host, harness::soon(&Host)).err(),
        Some(LoadError::Mismatch {
            library: "FxLineOther",
            found: Version::release("1.2.30"),
            expected: Version::release("1.3"),
            symbol: None,
        })
    );
    assert_eq!(
        fx::FxLineOther::open_by(&Host, harness::soon(&Host))
            .map(|_| ())
            .unwrap_err()
            .to_string(),
        "FxLineOther: found 1.2.0030, this build binds 1.3",
        "a version refusal names the two versions"
    );
    assert!(
        fx::FxMatch::open_by(&Host, harness::soon(&Host)).is_ok(),
        "1.2.0030 equals 1.2.30 by value"
    );
    assert_eq!(
        fx::FxMatchOther::open_by(&Host, harness::soon(&Host)).err(),
        Some(LoadError::Mismatch {
            library: "FxMatchOther",
            found: Version::release("1.2.30"),
            expected: Version::release("1.2.31"),
            symbol: None,
        })
    );
    let report = fx::FxReport::open_by(&Host, harness::soon(&Host))
        .expect("a report-only library is never refused");
    assert_eq!(report.version(), Version::number(10200));
    assert_eq!(
        table::<fx::FxReport>(&[("fxtick", &[])]).err(),
        Some(LoadError::NotOffered {
            library: "FxReport",
            symbol: Some("fxtick")
        }),
        "a report-only library resolves nothing"
    );
    let reported = fx::FxReported::open_by(&Host, harness::soon(&Host))
        .expect("a version reported only is never refused");
    assert_eq!(reported.version(), Version::number(10200));
    assert!(
        table::<fx::FxReported>(&[("fxtick", &[])]).is_ok(),
        "a library whose version is reported only still resolves its tables"
    );
}

#[test]
fn each_soname_is_found_in_the_process_by_its_own_witness() {
    if !harness::isolated(
        "each_soname_is_found_in_the_process_by_its_own_witness",
        &[],
    ) {
        return;
    }
    // Both objects in the process, global: each soname's lookup finds its own witness in its own
    // object, where one probe for both would land in the first object.
    assert!(harness::load(&Host, c"libfxpair_a.so.1", true));
    assert!(harness::load(&Host, c"libfxpair_b.so.1", true));
    let pair = fx::FxPair::open_by(&Host, harness::soon(&Host)).expect("both objects, in place");
    assert_eq!(pair.origin(), Origin::InProcess);
    let entries = table::<fx::FxPair>(&[("fxpair_a", &[]), ("fxpair_b", &[])]).expect("resolves");
    assert_eq!((call(entries[0]), call(entries[1])), (1, 2));
}

#[test]
fn each_sonames_own_version_is_checked_against_the_line() {
    if !harness::isolated("each_sonames_own_version_is_checked_against_the_line", &[]) {
        return;
    }
    // 1.2.0 in the first object is in the line 1.2; 1.3.1 in the second is not.
    assert_eq!(
        fx::FxPairLine::open_by(&Host, harness::soon(&Host)).err(),
        Some(LoadError::Mismatch {
            library: "FxPairLine",
            found: Version::release("1.3.1"),
            expected: Version::release("1.2"),
            symbol: None,
        })
    );
    assert_eq!(
        fx::FxPairLineAhead::open_by(&Host, harness::soon(&Host)).err(),
        Some(LoadError::Mismatch {
            library: "FxPairLineAhead",
            found: Version::release("1.2.0"),
            expected: Version::release("1.3"),
            symbol: None,
        })
    );
}

#[test]
fn a_node_library_with_no_node_found_names_its_highest_release_row() {
    if !harness::isolated(
        "a_node_library_with_no_node_found_names_its_highest_release_row",
        &[],
    ) {
        return;
    }
    let e = fx::FxNodeUnread::open_by(&Host, harness::soon(&Host))
        .expect_err("no listed node is defined");
    let LoadError::DriverTooOld {
        library: "FxNodeUnread",
        required,
        capability,
        consumer: "binding-test",
        ..
    } = e
    else {
        panic!("not a release row: {e:?}");
    };
    assert_eq!(
        (capability, required),
        ("fxnode:new-release", Version::release("27")),
        "the highest release row, not the first linked"
    );
}

#[test]
fn a_report_only_library_whose_reader_reads_nothing_is_found_unread() {
    if !harness::isolated(
        "a_report_only_library_whose_reader_reads_nothing_is_found_unread",
        &[],
    ) {
        return;
    }
    let found = fx::FxReportUnread::open_by(&Host, harness::soon(&Host))
        .expect("a report-only library is never refused");
    assert_eq!(found.version().to_string(), "unknown");
    assert!(
        table::<fx::FxReportUnread>(&[("fxtick", &[])]).is_ok(),
        "its tables resolve, as an ef_vi's do"
    );
}
