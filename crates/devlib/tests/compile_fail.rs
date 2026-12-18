//! What must not compile, against the real `#[devlib::table]`: each misuse is a compile error whose first line names the user's
//! mistake, spanned at the token it concerns.

#[test]
fn cf() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/cf/*.rs");
    // The facade's own promise: no internal module path is reachable.
    t.compile_fail("tests/cf_facade/*.rs");
}

/// What the lease pattern refuses at build time, over the mock owners: the owner dropped,
/// reached or re-entered from inside its own dispatch point, the storage or the parent ended
/// first, a lent value used, one shape's code given the other. The control is the right use.
#[test]
fn cf_lease() {
    let t = trybuild::TestCases::new();
    t.pass("tests/cf_lease/pass/control.rs");
    t.compile_fail("tests/cf_lease/*.rs");
}

/// What `catalogue!` refuses of a callback's declaration, each spanned where it is written.
#[test]
fn cf_callbacks() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/cf_callbacks/*.rs");
}
