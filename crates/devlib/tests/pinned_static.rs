//! A pinned library whose witnesses the executable itself exports: a program that links
//! some release of the library statically, with its symbols exported (build.rs exports
//! `fxset*` from every test binary). A pinned version is the release the declaration's
//! sonames belong to, and a copy in the executable has no soname, so it is refused.

use devlib::__private::fixtures::{self as fx, harness};
use devlib::LoadError;
use worldports_host::Host;

/// The program's own copy of the first witness: some other release's function.
#[unsafe(no_mangle)]
pub extern "C" fn fxset_env_init() -> i32 {
    -1
}

/// And of the second.
#[unsafe(no_mangle)]
pub extern "C" fn fxset_connect() -> i32 {
    -1
}

#[test]
fn a_static_copy_of_a_pinned_library_is_refused_and_not_named_the_pinned_release() {
    if !harness::isolated(
        "a_static_copy_of_a_pinned_library_is_refused_and_not_named_the_pinned_release",
        &[],
    ) {
        return;
    }
    // The two functions are the binary's own, and stay in it.
    assert_eq!(fxset_env_init() + fxset_connect(), -2);
    assert!(harness::global(&Host, c"fxset_env_init"), "exported");
    assert!(matches!(
        fx::FxSet::open(&Host),
        Err(LoadError::Mismatch {
            library: "FxSet",
            symbol: Some("fxset_env_init"),
            ..
        })
    ));
    // Nothing was opened beside the program's copy.
    assert!(!harness::mapped(&Host, c"libfxset_env.so.1"));
    let line = devlib::status::<fx::FxSet>(&Host).to_string();
    assert!(!line.contains("found 4.2"), "{line}");
}
