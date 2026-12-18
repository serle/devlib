//! The C types as declared here against the installed SPDK headers.
//!
//! A probe built by the host's C compiler prints each size, alignment, field offset, field
//! width and constant, and every line matches what Rust has. Where the headers, `pkg-config`
//! or a compiler is absent, the test says so and passes.

use std::fmt::Write as _;
use std::path::Path;

use devlib::test_util::{Headers, Skipped, absent, pkg_config};
use devlib_spdk::abi::{self, HEADERS, MACROS, TYPES};

/// Builds `source` as a C program with SPDK's flags and answers what it prints.
fn run(name: &str, source: &str) -> Result<String, Skipped> {
    let flags = pkg_config("spdk_nvme")?;
    let headers = Headers {
        family: "spdk",
        dir: Path::new(env!("CARGO_TARGET_TMPDIR")),
        headers: HEADERS,
        flags: &flags,
    };
    headers.run(name, source)
}

#[test]
fn every_type_is_laid_out_as_the_installed_headers_have_it() {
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
    match headers.layouts(&TYPES) {
        Ok(lines) => assert_eq!(lines, LINES, "47 types in six groups"),
        Err(skipped) => absent(&skipped.to_string()),
    }
}

/// How many lines the layouts are: one per type with a layout, field and constant.
const LINES: usize = 282;

/// The sizes this crate was written against: a layout that drifts with the headers is caught
/// above, and one that drifts from these is a new ABI.
#[test]
fn the_structures_have_the_sizes_of_spdk_26_01() {
    use core::mem::{align_of, offset_of, size_of};
    assert_eq!(size_of::<abi::spdk_env_opts>(), 128);
    assert_eq!(offset_of!(abi::spdk_env_opts, opts_size), 112);
    assert_eq!(abi::spdk_env_opts::sized().opts_size, 128);
    assert_eq!(size_of::<abi::spdk_pci_addr>(), 8);
    assert_eq!(size_of::<abi::spdk_nvme_transport_id>(), 564);
    assert_eq!(size_of::<abi::spdk_nvme_ctrlr_opts>(), 856);
    assert_eq!(offset_of!(abi::spdk_nvme_ctrlr_opts, opts_size), 592);
    assert_eq!(size_of::<abi::spdk_nvme_io_qpair_opts>(), 80);
    assert_eq!(offset_of!(abi::spdk_nvme_io_qpair_opts, opts_size), 72);
    assert_eq!(size_of::<abi::spdk_cpuset>(), 385);
    assert_eq!(size_of::<abi::spdk_bdev_io_wait_entry>(), 48);
    assert_eq!(offset_of!(abi::spdk_bdev_io_wait_entry, link), 32);
    assert_eq!(size_of::<abi::spdk_nvme_cpl>(), 16);
    assert_eq!(size_of::<abi::spdk_nvme_status>(), 2);
    assert_eq!(size_of::<abi::spdk_nvme_ctrlr_data>(), 4096);
    assert_eq!(align_of::<abi::spdk_nvme_ctrlr_data>(), 1);
    assert_eq!(offset_of!(abi::spdk_nvme_ctrlr_data, sn), 4);
    assert_eq!(offset_of!(abi::spdk_nvme_ctrlr_data, mn), 24);
    assert_eq!(offset_of!(abi::spdk_nvme_ctrlr_data, fr), 64);
    assert_eq!(offset_of!(abi::spdk_nvme_ctrlr_data, nn), 516);
    assert_eq!(offset_of!(abi::spdk_nvme_ctrlr_data, vwc), 525);
    assert_eq!(size_of::<abi::spdk_nvme_ns_data>(), 4096);
    assert_eq!(offset_of!(abi::spdk_nvme_ns_data, lbaf), 128);
}

/// The constants the headers define as macros have the values written here.
#[test]
fn the_macros_have_the_values_written_here() {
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
    c.push_str("    return 0;\n}\n");
    let said = match run("macros", &c) {
        Ok(said) => said,
        Err(skipped) => return absent(&skipped.to_string()),
    };
    let ours: Vec<String> = MACROS
        .iter()
        .map(|(name, value)| format!("{name} {value}"))
        .collect();
    assert_eq!(said.lines().collect::<Vec<_>>(), ours);
    assert_eq!(abi::SPDK_ENV_NUMA_ID_ANY, -1);
}

/// A run of C bit fields is one integer here: a C program sets each field alone, and the
/// integer it leaves is what this crate's getter for that field reads, and no other.
#[test]
fn the_status_bits_lie_where_the_getters_read() {
    let fields = ["p", "sc", "sct", "crd", "m", "dnr"];
    let mut c = String::from(
        "#include <stdio.h>\n#include <string.h>\n#include <spdk/nvme.h>\nint main(void) {\n",
    );
    for field in fields {
        let _ = writeln!(
            c,
            "    {{ struct spdk_nvme_cpl v; memset(&v, 0, sizeof v); v.status.{field} = ~0; printf(\"%u\\n\", (unsigned)v.status_raw); }}"
        );
    }
    // the volatile write cache's bit, and a block format's size field
    c.push_str(
        "    { struct spdk_nvme_ctrlr_data d; memset(&d, 0, sizeof d); d.vwc.present = 1; printf(\"%u\\n\", (unsigned)((unsigned char *)&d)[525]); }\n\
             { struct spdk_nvme_ns_data d; memset(&d, 0, sizeof d); d.lbaf[3].lbads = 12; d.flbas.format = 3; unsigned f; memcpy(&f, (char *)&d + 128 + 12, 4); printf(\"%u %u\\n\", f, (unsigned)((unsigned char *)&d)[26]); }\n\
             return 0;\n}\n",
    );
    let said = match run("bits", &c) {
        Ok(said) => said,
        Err(skipped) => return absent(&skipped.to_string()),
    };
    let lines: Vec<&str> = said.lines().collect();
    let status = |line: &str| abi::spdk_nvme_status {
        bits: line.parse().expect("a 16-bit number"),
    };
    let read = |s: abi::spdk_nvme_status| (s.p(), s.sc(), s.sct().0, s.crd(), s.m(), s.dnr());
    assert_eq!(read(status(lines[0])), (true, 0, 0, 0, false, false));
    assert_eq!(read(status(lines[1])), (false, 0xff, 0, 0, false, false));
    assert_eq!(read(status(lines[2])), (false, 0, 7, 0, false, false));
    assert_eq!(read(status(lines[3])), (false, 0, 0, 3, false, false));
    assert_eq!(read(status(lines[4])), (false, 0, 0, 0, true, false));
    assert_eq!(read(status(lines[5])), (false, 0, 0, 0, false, true));
    assert!(!status(lines[0]).is_error(), "the phase tag is no failure");
    assert!(status(lines[1]).is_error() && status(lines[2]).is_error());
    assert_eq!(lines[6], "1", "bit 0 of the cache byte");
    let mut ctrlr = abi::spdk_nvme_ctrlr_data::default();
    assert!(!ctrlr.vwc_present());
    ctrlr.vwc = 1;
    assert!(ctrlr.vwc_present());
    let mut ns = abi::spdk_nvme_ns_data::default();
    let (format, flbas) = lines[7].split_once(' ').expect("two numbers");
    ns.lbaf[3] = format.parse().expect("a number");
    ns.flbas = flbas.parse().expect("a number");
    assert_eq!(ns.block_size(), Some(4096));
    // An exponent no 32-bit size has is no size, in any build: the data is the far end's.
    ns.lbaf[3] = 32 << 16;
    assert_eq!(ns.block_size(), None);
    ns.lbaf[3] = 0xff << 16;
    assert_eq!(ns.block_size(), None);
    // Past sixteen formats, two more bits of `flbas` join the index.
    (ns.nlbaf, ns.flbas) = (63, 0x3 | (0x2 << 5));
    assert_eq!(ns.format_index(), 35);
    ns.lbaf[35] = 9 << 16;
    assert_eq!(ns.block_size(), Some(512));
    ns.nlbaf = 16;
    assert_eq!(ns.format_index(), 3, "ignored up to an `nlbaf` of 16");
    assert_eq!(lines.len(), 8);
}
