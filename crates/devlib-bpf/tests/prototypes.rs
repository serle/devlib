//! Every row's signature against the prototype in the installed `bpf/libbpf.h`: a C file that
//! assigns each function to a pointer of the type its row writes, which the host's C compiler
//! refuses where an argument is missing, out of order or of another type. Where the header or
//! a compiler is absent, the test says so and passes.

use std::path::Path;

use devlib::test_util::{Headers, absent};
use devlib_bpf::Bpf;
use devlib_bpf::abi::{CALLBACKS, HEADERS, TYPES};

/// The types a signature writes that C spells otherwise. The printer's argument list: on
/// x86-64 a `va_list` passed to a function is a pointer to its one element, which is what
/// Rust's `VaList` is. And the kernel's 64-bit word, which is `unsigned long long` where C's
/// `uint64_t` is `unsigned long`: the same size, and to C another type.
const SPELLED: &[(&str, &str)] = &[
    ("VaList", "__typeof__(((va_list *)0)[0][0]) *"),
    ("u64", "__u64"),
];

#[test]
fn every_row_is_written_as_the_installed_header_declares_it() {
    let headers = Headers {
        family: "bpf",
        dir: Path::new(env!("CARGO_TARGET_TMPDIR")),
        headers: HEADERS,
        flags: &[],
    };
    match headers.prototypes(&TYPES, SPELLED, Bpf::PROTOTYPES) {
        Ok(rows) => assert_eq!(rows, 24, "the catalogue's 24 functions"),
        Err(skipped) => return absent(&skipped.to_string()),
    }
    // A callback's type is what C calls into Rust with: each is compared with the header's own
    // type of that name, which no row's check does, since a row only names the type.
    match headers.callbacks(&TYPES, SPELLED, &CALLBACKS) {
        Ok(types) => assert_eq!(types, 2, "the printer and the sample callback"),
        Err(skipped) => absent(&skipped.to_string()),
    }
}

/// A row's doc comment is its method's: a row without one would leave a method that says only
/// that it calls the function.
#[test]
fn every_row_says_what_its_function_does() {
    let silent: Vec<_> = Bpf::PROTOTYPES
        .iter()
        .filter(|row| !row.documented)
        .map(|row| row.name)
        .collect();
    assert!(silent.is_empty(), "{silent:?}");
}
