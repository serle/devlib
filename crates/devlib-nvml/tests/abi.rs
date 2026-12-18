//! The declarations against the installed `nvml.h`: a probe built by the host's C compiler
//! prints each size, offset and constant, and a C file assigns each function to a pointer of
//! the type its row writes. Where the header or a compiler is absent, the test says so and
//! passes.

use std::path::Path;

use devlib::test_util::{Headers, absent};
use devlib_nvml::Nvml;
use devlib_nvml::abi::{HEADERS, TYPES};

fn headers() -> Headers<'static> {
    Headers {
        family: "nvml",
        dir: Path::new(env!("CARGO_TARGET_TMPDIR")),
        headers: HEADERS,
        flags: &[],
    }
}

#[test]
fn every_type_is_laid_out_as_the_installed_header_has_it() {
    match headers().layouts(&[TYPES]) {
        Ok(lines) => assert!(lines > 31, "the answer's codes alone are 31 lines: {lines}"),
        Err(skipped) => absent(&skipped.to_string()),
    }
}

#[test]
fn every_row_is_written_as_the_installed_header_declares_it() {
    match headers().prototypes(&[TYPES], &[], Nvml::PROTOTYPES) {
        Ok(rows) => assert_eq!(rows, 4, "every function of the catalogue"),
        Err(skipped) => absent(&skipped.to_string()),
    }
}
