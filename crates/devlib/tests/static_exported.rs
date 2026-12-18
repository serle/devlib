//! A static copy of libfxtick linked into this test binary, every `fxtick*` symbol exported
//! (`libfxtick.a`, and `-Wl,--export-dynamic-symbol=fxtick*` from build.rs): devlib uses it in
//! place, and refuses it beside a shared copy a third party loaded.

use core::ffi::{c_int, c_void};
use core::sync::atomic::AtomicBool;
use worldports::WorldCell;

use worldports_host::Host;

use devlib::__private::fixtures::{self as fx, harness};

use devlib::{LoadError, Origin, Version};

#[link(name = "fxtick", kind = "static")]
unsafe extern "C" {
    /// The application's own call into its static copy, which initialises it.
    safe fn fxtick() -> c_int;
}

fn table(entries: &[(&'static str, &[&'static str])]) -> Result<Vec<*const c_void>, LoadError> {
    let flag: &'static WorldCell<AtomicBool> = Box::leak(Box::new(WorldCell::new()));
    harness::resolve::<fx::FxTick>(&Host, &[], None, entries, flag)
}

fn call(addr: *const c_void) -> c_int {
    // SAFETY: the fixture entries called here are `int f(void)`.
    let f = unsafe { harness::entry::<unsafe extern "C" fn() -> c_int>(addr) };
    // SAFETY: they take no argument and touch only their own counter.
    unsafe { f() }
}

#[test]
fn an_exported_static_copy_is_used_in_place() {
    if !harness::isolated("an_exported_static_copy_is_used_in_place", &[]) {
        return;
    }
    assert_eq!(fxtick(), 1, "the application initialises its copy");
    let b = fx::FxTick::open_by(&Host, harness::soon(&Host)).expect("the static copy binds");
    assert_eq!(b.origin(), Origin::InProcess);
    assert_eq!(b.version(), Version::number(10200));
    assert!(
        harness::symbol_in(&Host, c"libfxtick.so.1", c"fxtick").is_none(),
        "no shared copy was opened"
    );
    let e =
        table(&[("fxtick", &[]), ("fxtick_count", &[])]).expect("every entry from the executable");
    assert!(
        harness::in_executable(&Host, e[0]),
        "the entry is the executable's"
    );
    assert_eq!(
        call(e[1]),
        1,
        "the bound table reaches the application's copy"
    );
    assert_eq!(call(e[0]), 2);
    assert_eq!(fxtick(), 3, "one counter: one copy");
}

#[test]
fn a_static_copy_beside_a_shared_one_is_refused() {
    if !harness::isolated("a_static_copy_beside_a_shared_one_is_refused", &[]) {
        return;
    }
    assert_eq!(fxtick(), 1);
    // A third party loads the shared copy, local to itself: the link map holds it, while the
    // probe finds the executable's export. The link-map lookup alone would bind the shared copy,
    // whose counter the application never touched (measured: 1 against 2).
    assert!(harness::load(&Host, c"libfxtick.so.1", false));
    let shared =
        harness::symbol_in(&Host, c"libfxtick.so.1", c"fxtick").expect("the third party's copy");
    assert_eq!(call(shared), 1, "a second copy, with its own counter");
    assert_eq!(fxtick(), 2);
    assert!(matches!(
        fx::FxTick::open_by(&Host, harness::soon(&Host)),
        Err(LoadError::Mismatch {
            library: "FxTick",
            symbol: Some("fxtick_version"),
            ..
        })
    ));
    assert!(matches!(
        table(&[("fxtick", &[])]),
        Err(LoadError::Mismatch {
            library: "FxTick",
            symbol: Some("fxtick_version"),
            ..
        })
    ));
}
