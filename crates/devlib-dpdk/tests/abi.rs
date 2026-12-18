//! The C types as declared here against the installed DPDK headers, and the build options the
//! transcriptions assume against the installed configuration.
//!
//! A probe built by the host's C compiler prints each size, alignment, field offset and
//! constant, and every line matches what Rust has. Where the headers, `pkg-config` or a
//! compiler is absent, the test says so and passes.

use std::fmt::Write as _;
use std::path::Path;

use devlib::test_util::{Headers, Skipped, absent, pkg_config};
use devlib_dpdk::abi::{ASSUMES, Assumed, HEADERS, TYPES};

/// Builds `source` as a C program with DPDK's flags and answers what it prints.
fn run(name: &str, source: &str) -> Result<String, Skipped> {
    let flags = pkg_config("libdpdk")?;
    let headers = Headers {
        family: "dpdk",
        dir: Path::new(env!("CARGO_TARGET_TMPDIR")),
        headers: HEADERS,
        flags: &flags,
    };
    headers.run(name, source)
}

#[test]
fn every_type_is_laid_out_as_the_installed_headers_have_it() {
    let flags = match pkg_config("libdpdk") {
        Ok(flags) => flags,
        Err(skipped) => return absent(&skipped.to_string()),
    };
    let headers = Headers {
        family: "dpdk",
        dir: Path::new(env!("CARGO_TARGET_TMPDIR")),
        headers: HEADERS,
        flags: &flags,
    };
    match headers.layouts(&TYPES) {
        Ok(lines) => assert!(
            lines > 300,
            "the port's own answer alone is 43 lines: {lines}"
        ),
        Err(skipped) => absent(&skipped.to_string()),
    }
}

/// The sizes this crate was written against: a layout that drifts with the
/// headers is caught above, and one that drifts from these is a new ABI.
#[test]
fn the_fast_path_structures_have_the_sizes_of_abi_26() {
    use core::mem::{offset_of, size_of};
    use devlib_dpdk::abi;
    assert_eq!(size_of::<abi::rte_mbuf>(), 128);
    assert_eq!(size_of::<abi::rte_mbuf_ext_shared_info>(), 24);
    assert_eq!(size_of::<abi::rte_mempool>(), 192);
    assert_eq!(size_of::<abi::rte_mempool_cache>(), 8256);
    assert_eq!(size_of::<abi::rte_mempool_ops>(), 128);
    assert_eq!(size_of::<abi::rte_eth_fp_ops>(), 128);
    assert_eq!(offset_of!(abi::rte_eth_fp_ops, tx_pkt_burst), 80);
    assert_eq!(size_of::<abi::rte_eth_conf>(), 2280);
    assert_eq!(size_of::<abi::rte_eth_dev_info>(), 376);
    assert_eq!(size_of::<abi::rte_eth_rxconf>(), 80);
    assert_eq!(size_of::<abi::rte_eth_txconf>(), 56);
    assert_eq!(size_of::<abi::rte_eth_link>(), 8);
    assert_eq!(size_of::<abi::rte_eth_stats>(), 64);
    assert_eq!(size_of::<abi::rte_pktmbuf_extmem>(), 32);
    assert_eq!(size_of::<abi::rte_mbuf_dynfield>(), 88);
    assert_eq!(size_of::<abi::rte_epoll_event>(), 48);
    assert_eq!(size_of::<abi::rte_flow_attr>(), 12);
    assert_eq!(size_of::<abi::rte_flow_error>(), 24);
}

/// One line per build option: its value, `unset`, or `set` for one defined with no number.
fn configuration() -> String {
    let mut c = String::from(
        "#include <stdio.h>\n#include <rte_ethdev.h>\n#include <rte_mempool.h>\n#include <rte_mbuf.h>\nint main(void) {\n",
    );
    for (name, _) in ASSUMES {
        let _ = writeln!(
            c,
            "#ifdef {name}\n    printf(\"{name} %lld\\n\", (long long)({name} + 0));\n#else\n    printf(\"{name} unset\\n\");\n#endif"
        );
    }
    c.push_str("    return 0;\n}\n");
    c
}

#[test]
fn the_installed_dpdk_is_built_as_the_transcriptions_assume() {
    let said = match run("config", &configuration()) {
        Ok(said) => said,
        Err(skipped) => return absent(&skipped.to_string()),
    };
    for ((name, assumed), line) in ASSUMES.iter().zip(said.lines()) {
        let found = line
            .strip_prefix(name)
            .map(str::trim)
            .unwrap_or_else(|| panic!("the probe's line for {name}: {line}"));
        match assumed {
            Assumed::Either => {}
            Assumed::Unset => assert_eq!(found, "unset", "{name}"),
            Assumed::Is(value) => assert_eq!(found, value.to_string(), "{name}"),
        }
    }
    assert_eq!(said.lines().count(), ASSUMES.len());
}

/// A run of C bit fields is one integer here: a C program sets each field alone, and the
/// integer it leaves is the mask this crate names for it.
#[test]
fn the_bit_fields_lie_where_the_masks_say() {
    use devlib_dpdk::abi;
    // Each line: the type, the field, and the bytes of the value with that field all ones.
    let fields = [
        ("struct rte_eth_txmode", "hw_vlan_reject_tagged"),
        ("struct rte_eth_txmode", "hw_vlan_reject_untagged"),
        ("struct rte_eth_txmode", "hw_vlan_insert_pvid"),
        ("struct rte_eth_intr_conf", "lsc"),
        ("struct rte_eth_intr_conf", "rxq"),
        ("struct rte_eth_intr_conf", "rmv"),
        ("struct rte_flow_attr", "ingress"),
        ("struct rte_flow_attr", "egress"),
        ("struct rte_flow_attr", "transfer"),
        ("struct rte_eth_rxseg_capa", "multi_pools"),
        ("struct rte_eth_rxseg_capa", "offset_allowed"),
        ("struct rte_eth_rxseg_capa", "offset_align_log2"),
        ("struct rte_eth_link", "link_duplex"),
        ("struct rte_eth_link", "link_autoneg"),
        ("struct rte_eth_link", "link_status"),
        ("struct rte_eth_link", "link_connector"),
    ];
    let mut c = String::from(
        "#include <stdio.h>\n#include <string.h>\n#include <rte_ethdev.h>\n#include <rte_flow.h>\nint main(void) {\n",
    );
    for (ty, field) in fields {
        let _ = writeln!(
            c,
            "    {{ {ty} v; memset(&v, 0, sizeof v); v.{field} = ~0; unsigned char *b = (unsigned char *)&v; \
             for (size_t i = 0; i < sizeof v; i++) printf(\"%02x\", b[i]); printf(\"\\n\"); }}"
        );
    }
    c.push_str("    return 0;\n}\n");
    let said = match run("bits", &c) {
        Ok(said) => said,
        Err(skipped) => return absent(&skipped.to_string()),
    };
    let hex = |bytes: &[u8]| {
        bytes.iter().fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
    };
    let txmode = |bit: u8| {
        let mut bytes = [0_u8; size_of::<abi::rte_eth_txmode>()];
        bytes[core::mem::offset_of!(abi::rte_eth_txmode, hw_vlan)] = bit;
        hex(&bytes)
    };
    let intr = |bit: u32| hex(&bit.to_ne_bytes());
    let attr = |bit: u32| hex(&[[0; 4], [0; 4], bit.to_ne_bytes()].concat());
    let capa = |bits: u8| hex(&[bits, 0, 0, 0, 0, 0, 0, 0]);
    let link = |shift: u32, mask: u64| hex(&(mask << shift).to_ne_bytes());
    let ours = [
        txmode(abi::rte_eth_txmode::HW_VLAN_REJECT_TAGGED),
        txmode(abi::rte_eth_txmode::HW_VLAN_REJECT_UNTAGGED),
        txmode(abi::rte_eth_txmode::HW_VLAN_INSERT_PVID),
        intr(abi::rte_eth_intr_conf::LSC),
        intr(abi::rte_eth_intr_conf::RXQ),
        intr(abi::rte_eth_intr_conf::RMV),
        attr(abi::rte_flow_attr::INGRESS),
        attr(abi::rte_flow_attr::EGRESS),
        attr(abi::rte_flow_attr::TRANSFER),
        capa(1),
        capa(1 << 1),
        capa(0xf << 2),
        link(32, 1),
        link(33, 1),
        link(34, 1),
        link(35, 0x3f),
    ];
    for (((ty, field), ours), theirs) in fields.iter().zip(&ours).zip(said.lines()) {
        assert_eq!(
            ours, theirs,
            "{ty}.{field}: Rust on the left, C on the right"
        );
    }
    assert_eq!(said.lines().count(), fields.len());
    // The getters read the same bits.
    let link = abi::rte_eth_link {
        val64: (0x2a << 35) | (1 << 34) | (1 << 32) | 10_000,
    };
    assert_eq!(
        (
            link.link_speed(),
            link.link_duplex(),
            link.link_autoneg(),
            link.link_status(),
            link.link_connector()
        ),
        (10_000, true, false, true, 0x2a)
    );
    let capa = abi::rte_eth_rxseg_capa {
        bits: 0b10_1101,
        ..Default::default()
    };
    assert_eq!(
        (
            capa.multi_pools(),
            capa.offset_allowed(),
            capa.offset_align_log2()
        ),
        (true, false, 0b1011)
    );
}
