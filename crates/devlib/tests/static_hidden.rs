//! A static copy of libfxtick linked into this test binary without exporting its symbols
//! (`libfxtick_hidden.a`, hidden visibility, which the test binaries' export flag cannot reach): the
//! loader cannot see it, so devlib opens the shared copy, a second one. Exporting a static copy is the linking binary's
//! obligation; this test pins what happens when it is not met.

use core::ffi::c_int;
use core::sync::atomic::AtomicBool;
use worldports::WorldCell;

use worldports_host::Host;

use devlib::__private::fixtures::{self as fx, harness};

use devlib::Origin;

#[link(name = "fxtick_hidden", kind = "static")]
unsafe extern "C" {
    /// The application's own call into its static copy.
    safe fn fxtick() -> c_int;
}

#[test]
fn a_hidden_static_copy_is_invisible_and_a_second_copy_is_opened() {
    if !harness::isolated(
        "a_hidden_static_copy_is_invisible_and_a_second_copy_is_opened",
        &[],
    ) {
        return;
    }
    assert_eq!(fxtick(), 1);
    assert!(
        !harness::global(&Host, c"fxtick_version"),
        "no dynamic symbol: the loader cannot see it"
    );
    let b = fx::FxTick::open_by(&Host, harness::soon(&Host)).expect("binds the shared copy");
    assert_eq!(b.origin(), Origin::Opened);
    let flag: &'static WorldCell<AtomicBool> = Box::leak(Box::new(WorldCell::new()));
    let e = harness::resolve::<fx::FxTick>(&Host, &[], None, &[("fxtick_count", &[])], flag)
        .expect("resolves in the shared copy");
    // SAFETY: `fxtick_count` is `int fxtick_count(void)`.
    let count = unsafe { harness::entry::<unsafe extern "C" fn() -> c_int>(e[0]) };
    // SAFETY: it takes no argument.
    let bound = unsafe { count() };
    assert_eq!(bound, 0, "two copies: the bound one never ticked");
    assert!(
        !harness::in_executable(&Host, e[0]),
        "the entry is the shared object's"
    );
}
