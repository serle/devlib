//! Every function row's signature against the prototype in the installed `infiniband/verbs.h`, and
//! every slot's against the type of the field that holds it: a C file that assigns each to a
//! pointer of the type its row writes, which the host's C
//! compiler refuses where an argument is missing, out of order or of another type. Where the
//! header or a compiler is absent, the test says so and passes.

use std::path::Path;

use devlib::test_util::{Headers, absent};
use devlib_ibverbs::Ibverbs;
use devlib_ibverbs::abi::{CALLBACKS, HEADERS, TYPES};

#[test]
fn every_row_is_written_as_the_installed_header_declares_it() {
    let headers = Headers {
        family: "ibverbs",
        dir: Path::new(env!("CARGO_TARGET_TMPDIR")),
        headers: HEADERS,
        flags: &[],
    };
    match headers.prototypes(&TYPES, &[], Ibverbs::PROTOTYPES) {
        Ok(rows) => assert_eq!(rows, 54, "the catalogue's 39 functions and 15 slots"),
        Err(skipped) => return absent(&skipped.to_string()),
    }
    // A callback's type is what C calls into Rust with: each is compared with the header's own
    // type of that name, which no row's check does, since a row only names the type.
    match headers.callbacks(&TYPES, &[], &CALLBACKS) {
        Ok(types) => assert_eq!(types, 0, "the family has no function type"),
        Err(skipped) => absent(&skipped.to_string()),
    }
}

/// A row's doc comment is its method's: a row without one would leave a method that says only
/// that it calls the function.
#[test]
fn every_row_says_what_its_function_does() {
    let silent: Vec<_> = Ibverbs::PROTOTYPES
        .iter()
        .filter(|row| !row.documented)
        .map(|row| row.name)
        .collect();
    assert!(silent.is_empty(), "{silent:?}");
}
