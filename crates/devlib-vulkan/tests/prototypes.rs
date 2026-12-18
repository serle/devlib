//! Every row's signature against the prototype in the installed `vulkan_core.h`: a C file that
//! assigns each command to a pointer of the type its row writes, which the host's C compiler
//! refuses where an argument is missing, out of order or of another type. Where the header or a
//! compiler is absent, the test says so and passes.

use std::path::Path;

use devlib::test_util::{Headers, absent};
use devlib_vulkan::Vulkan;
use devlib_vulkan::abi::{HEADERS, TYPES};

#[test]
fn every_row_is_written_as_the_installed_header_declares_it() {
    let headers = Headers {
        family: "vulkan",
        dir: Path::new(env!("CARGO_TARGET_TMPDIR")),
        headers: HEADERS,
        flags: &[],
    };
    match headers.prototypes(&TYPES, &[], Vulkan::PROTOTYPES) {
        Ok(rows) => assert_eq!(rows, 60, "every command of the catalogue"),
        Err(skipped) => absent(&skipped.to_string()),
    }
}

#[test]
fn every_row_has_its_doc_comment() {
    for row in Vulkan::PROTOTYPES {
        assert!(row.documented, "`{}` has no `///` line", row.name);
    }
    assert_eq!(Vulkan::PROTOTYPES.len(), 60);
}
