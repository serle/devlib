//! A static copy of libfxnode, a library that versions its symbols, linked into this test
//! binary with its symbols exported: an executable's export carries no node, so `dlvsym` finds
//! nothing where `dlsym` finds the symbol, and devlib refuses the
//! copy rather than resolve it or open a second one.

use core::ffi::c_int;
use worldports_host::Host;

use devlib::__private::fixtures::{self as fx, harness};
use devlib::LoadError;

#[link(name = "fxnode", kind = "static")]
unsafe extern "C" {
    /// The application's own call into its static copy.
    safe fn fxnode_a() -> c_int;
}

#[test]
fn a_static_copy_of_a_node_versioned_library_is_refused() {
    if !harness::isolated("a_static_copy_of_a_node_versioned_library_is_refused", &[]) {
        return;
    }
    assert_eq!(fxnode_a(), 12);
    assert!(
        harness::global(&Host, c"fxnode_a"),
        "dlsym finds the export"
    );
    assert!(
        !harness::global_at_node(&Host, c"fxnode_a", c"FXNODE_1.1"),
        "dlvsym does not"
    );
    assert!(!harness::global_at_node(&Host, c"fxnode_a", c"FXNODE_1.12"));
    assert!(!harness::global_at_node(&Host, c"fxnode_a", c"FXNODE_9.99"));
    assert!(
        harness::global_at_node(&Host, c"gnu_get_libc_version", c"GLIBC_2.2.5"),
        "a shared object's export carries its node"
    );
    let e = fx::FxNode::open_by(&Host, harness::soon(&Host))
        .expect_err("a static copy carries no node");
    assert!(matches!(
        e,
        LoadError::Mismatch {
            library: "FxNode",
            symbol: Some("fxnode_a"),
            ..
        }
    ));
    assert_eq!(
        e.to_string(),
        "FxNode: fxnode_a found in the wrong place: two copies, a preload, an entry from another \
         object, one soname in the process without the others, or a static copy of a library \
         resolved by node or bound by its release's name (a static copy carries no symbol \
         versions and no soname: link it shared)"
    );
    assert!(
        harness::symbol_in(&Host, c"libfxnode.so.1", c"fxnode_b").is_none(),
        "no shared copy was opened beside it"
    );
}
