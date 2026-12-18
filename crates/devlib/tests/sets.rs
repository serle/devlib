//! A library whose files only load together: `needs:` makes the declaration's
//! files and the files they use one set, opened in one call, and a pinned version names the
//! release that nothing answers. Against the `libfxset_*` fixtures, whose two files use each
//! other's symbols and a third file's and record none of it. Every test that loads a library
//! runs in a process of its own.

use core::ffi::{c_int, c_void};
use core::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use worldports::{Verdict, World, WorldCell};
use worldports_host::{Host, Observer, TypedCall, observed};

use devlib::__private::fixtures::{self as fx, harness};
use devlib::{Library, LoadError, Origin, Status, Version};

/// What a status says where a file of a set was found nowhere: where the loader looked.
const SET_SEARCH: &str = "  set: its files are looked for in the loader's cache and LD_LIBRARY_PATH, not through \
                          the program's RUNPATH";

/// Resolves `entries` over `L` in `w` as a table with no rows would.
fn table<L: Library>(
    w: &impl World,
    entries: &[(&'static str, &[&'static str])],
) -> Result<Vec<*const c_void>, LoadError> {
    let flag: &'static WorldCell<AtomicBool> = Box::leak(Box::new(WorldCell::new()));
    harness::resolve::<L>(w, &[], None, entries, flag)
}

/// Calls an `int f(void)` entry.
fn call(addr: *const c_void) -> c_int {
    // SAFETY: every fixture entry called here is `int f(void)`.
    let f = unsafe { harness::entry::<unsafe extern "C" fn() -> c_int>(addr) };
    // SAFETY: the fixture functions take no argument and keep no state.
    unsafe { f() }
}

/// The status's line, without the preload lines a caller's environment or host may add.
fn shown(s: &Status) -> String {
    s.to_string()
        .lines()
        .filter(|l| !l.starts_with("  LD_PRELOAD: ") && !l.starts_with("  /etc/ld.so.preload: "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The loader calls a world was told, each as its entry and its arguments.
#[derive(Default)]
struct Told {
    lines: Mutex<Vec<String>>,
    /// The entry to refuse, and the code to refuse it with.
    refuse: Option<(&'static str, &'static str)>,
}

impl Told {
    fn of(&self, entry: &str) -> Vec<String> {
        let lines = self.lines.lock().expect("no test panics holding it");
        lines
            .iter()
            .filter(|l| l.starts_with(entry))
            .cloned()
            .collect()
    }
}

impl Observer for Told {
    fn enter(&self, call: &TypedCall<'_>) -> Verdict {
        if !call.entry().starts_with("loader.") {
            return Verdict::Run;
        }
        let mut lines = self.lines.lock().expect("no test panics holding it");
        lines.push(format!("{}({call})", call.entry()));
        match self.refuse {
            Some((entry, code)) if call.entry() == entry => call.refusal(code),
            _ => Verdict::Run,
        }
    }
}

#[test]
fn neither_file_of_the_set_opens_alone() {
    if !harness::isolated("neither_file_of_the_set_opens_alone", &[]) {
        return;
    }
    for soname in [c"libfxset_env.so.1", c"libfxset_nvme.so.1"] {
        // Each uses the other's names and records nothing, so the loader refuses it alone.
        assert!(
            !harness::load(&Host, soname, false),
            "{soname:?} loaded alone"
        );
        assert!(!harness::mapped(&Host, soname));
    }
    assert!(
        harness::load(&Host, c"libfxset_sum.so.1", false),
        "the file they need loads alone"
    );
}

#[test]
fn a_set_opens_in_one_call_and_each_soname_has_a_handle_of_its_own() {
    if !harness::isolated(
        "a_set_opens_in_one_call_and_each_soname_has_a_handle_of_its_own",
        &[],
    ) {
        return;
    }
    let told = Arc::new(Told::default());
    let w = observed! { observer: told.clone() };
    let bound = fx::FxSet::open(&w).expect("the set opens");
    assert_eq!(bound.origin(), Origin::Opened);
    assert_eq!(
        bound.version(),
        Version::release("4.2"),
        "the release named"
    );
    assert_eq!(bound.floor(), None);

    // One call for the set, carrying its members in the order written: the sonames, then what
    // they need. No file is opened alone.
    assert_eq!(
        told.of("loader.open_set"),
        [
            r#"loader.open_set(["libfxset_env.so.1", "libfxset_nvme.so.1", "libfxset_sum.so.1"], LoadFlags(NOW))"#
        ]
    );
    assert!(told.of("loader.open(").is_empty(), "{:?}", told.lines);
    // Each member is asked of the link map before the set (is it there already?) and after it
    // (a soname's own handle; a needed file's object, which the set brought).
    let lookups = told.of("loader.in_process");
    assert_eq!(
        lookups,
        [
            r#"loader.in_process("libfxset_env.so.1")"#,
            r#"loader.in_process("libfxset_nvme.so.1")"#,
            r#"loader.in_process("libfxset_sum.so.1")"#,
            r#"loader.in_process("libfxset_env.so.1")"#,
            r#"loader.in_process("libfxset_nvme.so.1")"#,
            r#"loader.in_process("libfxset_sum.so.1")"#,
        ]
    );

    // Each entry resolves through the handle of the file that exports it, and the two files
    // reach each other and the needed file: 40 + 2, and 40 + 1.
    let init = table::<fx::FxSet>(&w, &[("fxset_env_init", &[])]).expect("resolves")[0];
    let connect = table::<fx::FxSet>(&w, &[("fxset_connect", &[])]).expect("resolves")[0];
    assert_eq!((call(init), call(connect)), (42, 41));
    // A needed file joins the scope and is not bound: none of its names is an entry.
    assert_eq!(
        table::<fx::FxSet>(&w, &[("fxset_sum", &[])]).err(),
        Some(LoadError::NotOffered {
            library: "FxSet",
            symbol: Some("fxset_sum")
        })
    );
    // Nothing of the set is in the global scope.
    for name in [c"fxset_env_init", c"fxset_connect", c"fxset_sum"] {
        assert!(!harness::global(&Host, name), "{name:?} is global");
    }

    let status = devlib::status::<fx::FxSet>(&w);
    assert_eq!(
        shown(&status),
        "libfxset_env.so.1  found 4.2 (by soname)   ok"
    );
    assert_eq!(
        told.of("loader.open_set").len(),
        1,
        "the status opened nothing"
    );
}

#[test]
fn a_second_declaration_finds_the_set_in_the_process_and_must_have_its_own_needs() {
    if !harness::isolated(
        "a_second_declaration_finds_the_set_in_the_process_and_must_have_its_own_needs",
        &[],
    ) {
        return;
    }
    fx::FxSet::open(&Host).expect("the set opens");
    let told = Arc::new(Told::default());
    let w = observed! { observer: told.clone() };
    // `FxSetOptional` has the same files and every file it must have is in the process: they
    // are devlib's own, whichever world of the process asks, and nothing is opened.
    let bound = fx::FxSetOptional::open(&w).expect("found in place");
    assert_eq!(bound.origin(), Origin::Opened);
    assert!(told.of("loader.open").is_empty(), "{:?}", told.lines);
    assert!(told.of("loader.open_set").is_empty(), "{:?}", told.lines);
    assert_eq!(
        shown(&devlib::status::<fx::FxSetOptional>(&w)),
        "libfxset_env.so.1  found 4.2 (by soname)   ok"
    );
    // `FxSetMissing` has the same files too, and must have one no machine has: finding its
    // sonames in the process is not enough. It is refused, and its line names the file.
    assert!(matches!(
        fx::FxSetMissing::open(&w),
        Err(LoadError::NotOffered {
            library: "FxSetMissing",
            ..
        })
    ));
    let line = devlib::status::<fx::FxSetMissing>(&w).to_string();
    assert!(
        line.contains("needs: libfxset_gone.so.1 (not installed)"),
        "{line}"
    );
}

#[test]
fn an_optional_member_that_is_not_installed_is_left_out() {
    if !harness::isolated("an_optional_member_that_is_not_installed_is_left_out", &[]) {
        return;
    }
    let told = Arc::new(Told::default());
    let w = observed! { observer: told.clone() };
    fx::FxSetOptional::open(&w).expect("the set opens without its optional member");
    assert_eq!(
        told.of("loader.open_set"),
        [
            r#"loader.open_set(["libfxset_env.so.1", "libfxset_nvme.so.1", "libfxset_gone.so.1", "libfxset_sum.so.1"], LoadFlags(NOW))"#,
            r#"loader.open_set(["libfxset_env.so.1", "libfxset_nvme.so.1", "libfxset_sum.so.1"], LoadFlags(NOW))"#,
        ]
    );
    let init = table::<fx::FxSetOptional>(&w, &[("fxset_env_init", &[])]).expect("resolves")[0];
    assert_eq!(call(init), 42);
    assert_eq!(
        shown(&devlib::status::<fx::FxSetOptional>(&w)),
        [
            "libfxset_env.so.1  found 4.2 (by soname)   ok",
            "  needs: libfxset_gone.so.1 left out (optional)",
        ]
        .join("\n")
    );
}

#[test]
fn a_required_member_that_is_not_installed_refuses_the_library_and_is_named() {
    if !harness::isolated(
        "a_required_member_that_is_not_installed_refuses_the_library_and_is_named",
        &[],
    ) {
        return;
    }
    let refused = LoadError::NotOffered {
        library: "FxSetMissing",
        symbol: None,
    };
    assert_eq!(fx::FxSetMissing::open(&Host).err(), Some(refused));
    // All or none: no member stayed loaded.
    for soname in [
        c"libfxset_env.so.1",
        c"libfxset_nvme.so.1",
        c"libfxset_sum.so.1",
    ] {
        assert!(!harness::mapped(&Host, soname), "{soname:?} stayed loaded");
    }
    let status = devlib::status::<fx::FxSetMissing>(&Host);
    assert_eq!(status.outcome(), Err(refused));
    assert_eq!(
        shown(&status),
        [
            "libfxset_env.so.1  absent   not offered",
            "  needs: libfxset_gone.so.1 (not installed)",
            SET_SEARCH,
            "  loader: libfxset_gone.so.1: cannot open shared object file: No such file or directory",
        ]
        .join("\n")
    );
}

#[test]
fn a_set_left_a_file_short_says_which_member_was_left_out_and_what_the_loader_missed() {
    if !harness::isolated(
        "a_set_left_a_file_short_says_which_member_was_left_out_and_what_the_loader_missed",
        &[],
    ) {
        return;
    }
    let status = devlib::status::<fx::FxSetShort>(&Host);
    assert_eq!(
        status.outcome(),
        Err(LoadError::NotOffered {
            library: "FxSetShort",
            symbol: None
        })
    );
    let shown = shown(&status);
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(
        lines[..2],
        [
            "libfxset_short.so.1  failed to load   not offered",
            "  needs: libfxset_gone.so.1 left out (optional)",
        ]
    );
    // The loader names the file by the path it found it at, and the name it could not find.
    assert!(
        lines[2].starts_with("  loader: ")
            && lines[2].ends_with("libfxset_short.so.1: undefined symbol: fxset_gone_value"),
        "{shown}"
    );
    assert_eq!(lines.len(), 3, "{shown}");
}

#[test]
fn a_file_of_the_librarys_own_that_is_not_installed_is_the_one_the_line_names() {
    if !harness::isolated(
        "a_file_of_the_librarys_own_that_is_not_installed_is_the_one_the_line_names",
        &[],
    ) {
        return;
    }
    let status = devlib::status::<fx::FxSetAbsent>(&Host);
    assert_eq!(
        shown(&status),
        ["libfxset_gone.so.1  absent   not offered", SET_SEARCH].join("\n")
    );
    assert!(!harness::mapped(&Host, c"libfxset_env.so.1"));
}

#[test]
fn a_refused_set_is_the_librarys_absence_and_no_file_is_opened_alone() {
    if !harness::isolated(
        "a_refused_set_is_the_librarys_absence_and_no_file_is_opened_alone",
        &[],
    ) {
        return;
    }
    let told = Arc::new(Told {
        refuse: Some(("loader.open_set", "ENOENT")),
        ..Told::default()
    });
    let w = observed! { observer: told.clone() };
    assert_eq!(
        fx::FxSet::open(&w).err(),
        Some(LoadError::NotOffered {
            library: "FxSet",
            symbol: None
        })
    );
    assert_eq!(told.of("loader.open_set").len(), 1);
    assert!(told.of("loader.open(").is_empty(), "{:?}", told.lines);
    // A refusal of the call answers for the set's first member, a file of the library's own.
    let line = shown(&devlib::status::<fx::FxSet>(&w));
    assert_eq!(
        line,
        ["libfxset_env.so.1  absent   not offered", SET_SEARCH].join("\n")
    );
    assert!(!harness::mapped(&Host, c"libfxset_env.so.1"));
}

/// A library that declares a file another library's set only needs: where devlib brought that
/// file in with the set, it is devlib's own copy, and the library's other files are opened
/// beside it.
#[test]
fn a_file_a_set_brought_in_serves_the_library_that_declares_it() {
    if !harness::isolated(
        "a_file_a_set_brought_in_serves_the_library_that_declares_it",
        &[],
    ) {
        return;
    }
    let told = Arc::new(Told::default());
    let w = observed! { observer: told.clone() };
    let set = fx::FxSet::open(&w).expect("the set opens");
    assert_eq!(set.origin(), Origin::Opened);
    assert!(harness::mapped(&w, c"libfxset_sum.so.1"));
    assert!(!harness::mapped(&w, c"libfxpair_b.so.1"));

    let pair = fx::FxSumPair::open(&w).expect("one file is the set's, the other is opened");
    assert_eq!(pair.origin(), Origin::Opened, "devlib opened both");
    // Only the file that was not there is opened; the set's is found, never opened again.
    assert_eq!(
        told.of("loader.open("),
        [r#"loader.open("libfxpair_b.so.1", LoadFlags(NOW))"#]
    );
    let sum = table::<fx::FxSumPair>(&w, &[("fxset_sum", &[])]).expect("resolves")[0];
    let through_set = harness::symbol_in(&w, c"libfxset_sum.so.1", c"fxset_sum");
    assert_eq!(Some(sum), through_set, "one object serves both libraries");
    assert_eq!(
        call(table::<fx::FxSumPair>(&w, &[("fxpair_b", &[])]).expect("resolves")[0]),
        2
    );
}

/// The same file loaded by a third party is a copy of another origin: the library is refused
/// before anything is opened, as any library partly in the process is.
#[test]
fn a_file_a_third_party_loaded_does_not() {
    if !harness::isolated("a_file_a_third_party_loaded_does_not", &[]) {
        return;
    }
    assert!(harness::load(&Host, c"libfxset_sum.so.1", false));
    assert!(matches!(
        fx::FxSumPair::open(&Host),
        Err(LoadError::Mismatch {
            library: "FxSumPair",
            symbol: Some("libfxset_sum.so.1"),
            ..
        })
    ));
    assert!(!harness::mapped(&Host, c"libfxpair_b.so.1"));
}
