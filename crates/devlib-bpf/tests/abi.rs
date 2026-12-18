//! The C types as declared here against the installed libbpf and kernel headers.
//!
//! A probe built by the host's C compiler prints each size, alignment, field offset, field
//! width and constant, and every line matches what Rust has. Where the headers or a compiler
//! are absent, the test says so and passes.

use std::fmt::Write as _;
use std::path::Path;

use devlib::test_util::{Headers, absent};
use devlib_bpf::abi::{self, HEADERS, MACROS, TYPES};
use devlib_bpf::codes;

fn headers() -> Headers<'static> {
    Headers {
        family: "bpf",
        dir: Path::new(env!("CARGO_TARGET_TMPDIR")),
        headers: HEADERS,
        flags: &[],
    }
}

#[test]
fn every_type_is_laid_out_as_the_installed_headers_have_it() {
    match headers().layouts(&TYPES) {
        Ok(lines) => assert_eq!(lines, LINES, "ten types in two groups"),
        Err(skipped) => absent(&skipped.to_string()),
    }
}

/// How many lines the layouts are: one per type with a layout, field and constant.
const LINES: usize = 33;

/// The sizes this crate was written against: a layout that drifts with the headers is caught
/// above, and one that drifts from these is a new ABI.
#[test]
fn the_structures_have_the_sizes_of_libbpf_1_6() {
    use core::mem::{offset_of, size_of};
    assert_eq!(size_of::<abi::bpf_object_open_opts>(), 88);
    assert_eq!(offset_of!(abi::bpf_object_open_opts, kernel_log_buf), 56);
    assert_eq!(offset_of!(abi::bpf_object_open_opts, bpf_token_path), 80);
    assert_eq!(abi::bpf_object_open_opts::sized().sz, 88);
    assert_eq!(size_of::<abi::bpf_xdp_query_opts>(), 48);
    assert_eq!(offset_of!(abi::bpf_xdp_query_opts, feature_flags), 32);
    assert_eq!(abi::bpf_xdp_query_opts::sized().sz, 48);
    assert_eq!(size_of::<abi::ring_buffer_opts>(), 8);
    assert_eq!(abi::ring_buffer_opts::sized().sz, 8);
}

/// The numbers the kernel's headers name, and libbpf's own failure codes, have the values
/// written here.
#[test]
fn the_macros_and_the_codes_have_the_values_written_here() {
    let mut c = String::from("#include <stdio.h>\n");
    for header in HEADERS {
        let _ = writeln!(c, "#include {header}");
    }
    c.push_str("int main(void) {\n");
    for (name, _) in MACROS {
        let _ = writeln!(
            c,
            "    printf(\"{name} %llu\\n\", (unsigned long long)({name}));"
        );
    }
    for (name, _) in codes::ALL {
        let _ = writeln!(
            c,
            "    printf(\"{name} %d\\n\", (int)LIBBPF_ERRNO__{name});"
        );
    }
    c.push_str("    return 0;\n}\n");
    let said = match headers().run("macros", &c) {
        Ok(said) => said,
        Err(skipped) => return absent(&skipped.to_string()),
    };
    let ours: Vec<String> = MACROS
        .iter()
        .map(|(name, value)| format!("{name} {value}"))
        .chain(
            codes::ALL
                .iter()
                .map(|(name, code)| format!("{name} {code}")),
        )
        .collect();
    assert_eq!(said.lines().collect::<Vec<_>>(), ours);
    assert_eq!((MACROS.len(), codes::ALL.len()), (12, 14));
    assert_eq!(codes::LIBELF.get(), 4000);
    assert_eq!(codes::NLPARSE.get(), 4013);
}
