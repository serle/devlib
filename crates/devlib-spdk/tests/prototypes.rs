//! Every function row's signature against the prototype in the installed SPDK headers: a C
//! file that assigns each function to a pointer of the type its row writes, which the host's C
//! compiler refuses where an argument is missing, out of order or of another type. Where the
//! headers or a compiler is absent, the test says so and passes.

use std::path::Path;

use devlib::test_util::{Headers, absent, pkg_config};
use devlib_spdk::Spdk;
use devlib_spdk::abi::{CALLBACKS, HEADERS, TYPES};

#[test]
fn every_row_is_written_as_the_installed_headers_declare_it() {
    let flags = match pkg_config("spdk_nvme") {
        Ok(flags) => flags,
        Err(skipped) => return absent(&skipped.to_string()),
    };
    let headers = Headers {
        family: "spdk",
        dir: Path::new(env!("CARGO_TARGET_TMPDIR")),
        headers: HEADERS,
        flags: &flags,
    };
    // C's name for a signed size.
    let spelled = [("isize", "ssize_t")];
    match headers.prototypes(&TYPES, &spelled, Spdk::PROTOTYPES) {
        Ok(rows) => assert_eq!(rows, 95, "every function of the catalogue"),
        Err(skipped) => return absent(&skipped.to_string()),
    }
    // A callback's type is what C calls into Rust with: each is compared with the header's own
    // type of that name, which no row's check does, since a row only names the type.
    match headers.callbacks(&TYPES, &spelled, &CALLBACKS) {
        Ok(types) => assert_eq!(types, 13, "every function type of `abi`"),
        Err(skipped) => absent(&skipped.to_string()),
    }
}

/// A row's doc comment is its method's: a row without one would leave a method that says only
/// that it calls the function.
#[test]
fn every_row_says_what_its_function_does() {
    let silent: Vec<_> = Spdk::PROTOTYPES
        .iter()
        .filter(|row| !row.documented)
        .map(|row| row.name)
        .collect();
    assert!(silent.is_empty(), "{silent:?}");
}
