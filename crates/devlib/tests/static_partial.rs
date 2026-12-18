//! A static copy of libfxtick linked into this test binary, only its version function exported
//! (`libfxtick_partial.a`: every other symbol has hidden visibility): a table whose entries would come
//! from two objects is refused.

use core::ffi::{c_int, c_void};
use core::sync::atomic::AtomicBool;
use worldports_host::Host;

use devlib::__private::fixtures::{self as fx, harness};

use devlib::{LoadError, Origin};

#[link(name = "fxtick_partial", kind = "static")]
unsafe extern "C" {
    /// The application's own call into its static copy, so the archive member is linked.
    safe fn fxtick() -> c_int;
}

fn table(entries: &[(&'static str, &[&'static str])]) -> Result<Vec<*const c_void>, LoadError> {
    let flag: &'static worldports::WorldCell<AtomicBool> =
        Box::leak(Box::new(worldports::WorldCell::new()));
    harness::resolve::<fx::FxTick>(&Host, &[], None, entries, flag)
}

#[test]
fn the_probes_view_the_main_programs_handle_searches_the_global_scope() {
    if !harness::isolated(
        "the_probes_view_the_main_programs_handle_searches_the_global_scope",
        &[],
    ) {
        return;
    }
    assert_eq!(fxtick(), 1);
    assert!(
        harness::load(&Host, c"libfxtick.so.1", true),
        "another component's RTLD_GLOBAL load"
    );
    let version = harness::via_main_program(&Host, c"fxtick_version").expect("exported");
    assert!(
        harness::in_executable(&Host, version),
        "the version function is the executable's"
    );
    let tick = harness::via_main_program(&Host, c"fxtick").expect("found in the global scope");
    assert!(!harness::in_executable(&Host, tick), "not the executable's");
    let file = harness::file_at(&Host, tick).expect("a shared object's");
    assert!(
        file.to_string_lossy().contains("libfxtick.so.1"),
        "{}",
        file.display()
    );
    // devlib asks the link map too, which holds the shared copy: two copies, refused at bind.
    assert!(matches!(
        fx::FxTick::open_by(&Host, harness::soon(&Host)),
        Err(LoadError::Mismatch {
            library: "FxTick",
            symbol: Some("fxtick_version"),
            ..
        })
    ));
}

#[test]
fn an_entry_from_another_object_is_refused() {
    if !harness::isolated("an_entry_from_another_object_is_refused", &[]) {
        return;
    }
    assert_eq!(fxtick(), 1);
    // Another library, under another soname, defines `fxtick` in the global scope: the link map
    // holds no libfxtick, so the static copy binds in place, and its table's `fxtick` would
    // come from the other object.
    assert!(harness::load(&Host, &harness::path("libfxshadow.so"), true));
    let b = fx::FxTick::open_by(&Host, harness::soon(&Host)).expect("the static copy binds");
    assert_eq!(b.origin(), Origin::InProcess);
    assert!(
        table(&[("fxtick_version", &[])]).is_ok(),
        "the exported entry is the executable's"
    );
    assert!(matches!(
        table(&[("fxtick_version", &[]), ("fxtick", &[])]),
        Err(LoadError::Mismatch {
            library: "FxTick",
            symbol: Some("fxtick"),
            ..
        })
    ));
}

#[test]
fn an_unexported_entry_is_not_offered() {
    if !harness::isolated("an_unexported_entry_is_not_offered", &[]) {
        return;
    }
    assert_eq!(fxtick(), 1);
    assert_eq!(
        fx::FxTick::open_by(&Host, harness::soon(&Host))
            .expect("the static copy binds")
            .origin(),
        Origin::InProcess
    );
    assert_eq!(
        table(&[("fxtick", &[])]).err(),
        Some(LoadError::NotOffered {
            library: "FxTick",
            symbol: Some("fxtick")
        })
    );
}
