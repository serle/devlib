//! Kernel-side floors on this host: each device found in sysfs is checked on a route,
//! and a family this host lacks is skipped with a line saying so.

use std::fs;
use std::io::Write as _;
use std::path::Path;

use devlib::{Device, LoadError, Version};
use devlib_dpdk::Dpdk;
use devlib_efvi::Efvi;
use devlib_ibverbs::Ibverbs;
use worldports_host::Host;

/// The first device under `class` whose PCI function is `vendor` with one of `devices`.
fn find(class: &str, vendor: &str, devices: &[&str]) -> Option<String> {
    let id = |dir: &Path, file: &str| {
        fs::read_to_string(dir.join("device").join(file))
            .map(|s| s.trim().to_owned())
            .unwrap_or_default()
    };
    let mut names: Vec<String> = fs::read_dir(class)
        .ok()?
        .flatten()
        .filter(|e| {
            let dir = e.path();
            id(&dir, "vendor") == vendor && devices.contains(&id(&dir, "device").as_str())
        })
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names.into_iter().next()
}

fn skip(why: &str) {
    let _ = writeln!(std::io::stderr(), "skipped: {why}");
}

#[test]
fn a_connectx_rdma_device_meets_the_mlx5_pmds_floor() {
    let Some(name) = find(
        "/sys/class/infiniband",
        "0x15b3",
        &["0x101f", "0x101d", "0x1021"],
    ) else {
        return skip("no ConnectX-6 Lx, 6 Dx or 7 RDMA device on this host");
    };
    let device = Device::rdma(&name);
    assert_eq!(device.check::<Dpdk>(&Host), Ok(()));
    let status = device.status::<Dpdk>(&Host);
    assert_eq!(
        status.floor(),
        None,
        "a device's floor is its family's, in the line"
    );
    assert!(status.rows().is_empty() && status.resolved().is_empty());
    let line = status.to_string();
    let fw = fs::read_to_string(format!("/sys/class/infiniband/{name}/fw_ver")).expect("fw_ver");
    assert!(
        line.starts_with(&format!(
            "{:<16}  found {}   floor ",
            format!("{name} firmware"),
            fw.trim()
        )) && line.ends_with("   ok"),
        "{line}"
    );
    let _ = writeln!(std::io::stderr(), "{line}");

    // Plain verbs has no firmware floor beyond the kernel's; ef_vi's route has rows for sfc only.
    assert_eq!(device.check::<Ibverbs>(&Host), Ok(()));
    let line = device.status::<Ibverbs>(&Host).to_string();
    assert!(
        line.ends_with("   no firmware rows on Ibverbs's route"),
        "{line}"
    );
    let line = device.status::<Efvi>(&Host).to_string();
    assert!(line.contains("   no firmware rows for ConnectX-"), "{line}");
    assert!(line.ends_with(" on Efvi's route"), "{line}");
}

#[test]
fn an_e810_rdma_device_is_refused_with_the_netdev_hint() {
    let e810 = ["0x1591", "0x1592", "0x1593", "0x1599", "0x159a", "0x159b"];
    let Some(name) = find("/sys/class/infiniband", "0x8086", &e810) else {
        return skip("no E810 RDMA device on this host");
    };
    let device = Device::rdma(&name);
    let Err(LoadError::Mismatch {
        library,
        expected,
        symbol: None,
        ..
    }) = device.check::<Dpdk>(&Host)
    else {
        panic!(
            "an E810's fw_ver is not its NVM: {:?}",
            device.check::<Dpdk>(&Host)
        );
    };
    assert_eq!(library, "E810 NVM, read through Device::netdev");
    assert_eq!(expected, Version::release("4.90"));
    let line = device.status::<Dpdk>(&Host).to_string();
    assert!(
        line.ends_with(
            "   floor 4.90 (E810)   E810 NVM, read through Device::netdev: found 1.71, this build binds 4.90"
        ) || !line.contains("found 1.71"),
        "{line}"
    );
    assert!(line.contains("   floor 4.90 (E810)   "), "{line}");
    let _ = writeln!(std::io::stderr(), "{line}");
}

#[test]
fn a_netdev_is_read_through_ethtool() {
    let Some(name) = fs::read_dir("/sys/class/net").ok().and_then(|d| {
        let mut names: Vec<String> = d
            .flatten()
            .filter(|e| e.path().join("device").exists())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        names.into_iter().next()
    }) else {
        return skip("no network interface backed by a device");
    };
    let line = Device::netdev(&name).status::<Dpdk>(&Host).to_string();
    assert!(line.starts_with(&format!("{name} firmware")), "{line}");
    let _ = writeln!(std::io::stderr(), "{line}");
}

#[test]
fn an_absent_device_is_not_offered() {
    let device = Device::rdma("devlib-no-such-device");
    assert_eq!(
        device.check::<Dpdk>(&Host),
        Err(LoadError::NotOffered {
            library: "RDMA device devlib-no-such-device",
            symbol: None
        }),
        "the refusal names the device"
    );
    assert_eq!(
        device.status::<Dpdk>(&Host).to_string(),
        "devlib-no-such-device firmware  absent   not offered"
    );
    let device = Device::netdev("../lo");
    assert_eq!(
        device.check::<Dpdk>(&Host),
        Err(LoadError::NotOffered {
            library: "network interface ../lo",
            symbol: None
        })
    );
}
