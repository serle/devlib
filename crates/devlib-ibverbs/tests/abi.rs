//! The C types as declared here against the installed `infiniband/verbs.h`: a probe built by
//! the host's C compiler prints each size, alignment, field offset and constant, and every
//! line matches what Rust has. Where the header or a compiler is absent, the test says so and
//! passes.

use std::path::Path;

use devlib::test_util::{Headers, absent};
use devlib_ibverbs::abi::{HEADERS, TYPES};

#[test]
fn every_type_is_laid_out_as_the_installed_header_has_it() {
    let headers = Headers {
        family: "ibverbs",
        dir: Path::new(env!("CARGO_TARGET_TMPDIR")),
        headers: HEADERS,
        flags: &[],
    };
    match headers.layouts(&TYPES) {
        // Exactly: a group dropped from `TYPES` would pass a floor.
        Ok(lines) => assert_eq!(lines, 591, "72 types in six groups"),
        Err(skipped) => absent(&skipped.to_string()),
    }
}
