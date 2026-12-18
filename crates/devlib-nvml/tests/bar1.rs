//! BAR1 on the real GPU, and what is refused. Where the library or a device is absent, each test
//! says so and passes.

use devlib::LoadError;
use devlib::test_util::{Seen, Watch, absent};
use devlib_nvml::abi::nvmlReturn_t;
use devlib_nvml::{NotEnded, Session};
use std::fs;
use worldports_host::observed;

#[devlib::table(library = devlib_nvml::Nvml)]
struct Lib {
    nvmlInit_v2: _,
    nvmlShutdown: _,
    nvmlDeviceGetHandleByUUID: _,
    nvmlDeviceGetBAR1MemoryInfo: _,
}

/// The table over `$w`, or the test ends, saying why.
macro_rules! lib {
    ($w:expr) => {
        match Lib::resolve(&$w) {
            Ok(lib) => lib,
            Err(LoadError::NotOffered { symbol: None, .. }) => {
                return absent("libnvidia-ml.so.1 is not installed");
            }
            Err(other) => panic!("NVML is installed and did not resolve: {other}"),
        }
    };
}

/// The first GPU's UUID as the kernel driver lists it, and its PCI address.
fn installed() -> Option<([u8; 16], String)> {
    let gpus = fs::read_dir("/proc/driver/nvidia/gpus").ok()?;
    gpus.flatten().find_map(|gpu| {
        let facts = fs::read_to_string(gpu.path().join("information")).ok()?;
        let hex: String = facts
            .lines()
            .find_map(|line| line.strip_prefix("GPU UUID:"))?
            .trim()
            .strip_prefix("GPU-")?
            .replace('-', "");
        let uuid = u128::from_str_radix(&hex, 16).ok()?.to_be_bytes();
        Some((uuid, gpu.file_name().into_string().ok()?))
    })
}

/// The size of the PCI resource `bar1` is, from the kernel's list of the device's windows.
fn window(pci: &str) -> Option<u64> {
    let windows = fs::read_to_string(format!("/sys/bus/pci/devices/{pci}/resource")).ok()?;
    let mut ends = windows
        .lines()
        .nth(1)?
        .split_whitespace()
        .map(|word| u64::from_str_radix(word.trim_start_matches("0x"), 16).ok());
    let (start, end) = (ends.next()??, ends.next()??);
    Some(end - start + 1)
}

#[test]
fn bar1_is_the_size_the_kernel_gives_the_window() {
    let watch = Watch::family("nvml");
    let w = observed! { observer: watch.clone() };
    let lib = lib!(w);
    let Some((uuid, pci)) = installed() else {
        return absent("no NVIDIA GPU is on this host");
    };
    let session = Session::start(&lib).expect("the driver is loaded");
    let device = session.device(&lib, uuid).expect("the installed device");
    let bar1 = device.bar1(&lib).expect("a device that reports BAR1");
    println!("bar1: {} of {} bytes free", bar1.free, bar1.total);
    assert!(bar1.free > 0 && bar1.free <= bar1.total, "{bar1:?}");
    assert_eq!(Some(bar1.total), window(&pci), "the PCI window of {pci}");

    // A device holds the session: the library is not shut down under it.
    assert_eq!(session.counts(), 2);
    let refused = session.shutdown().expect_err("the device holds a count");
    assert_eq!(refused.error(), &NotEnded::Shared);
    drop(device);
    refused.into_owner().shutdown().expect("the last count");
    assert_eq!(watch.of("nvml.nvmlShutdown"), Seen::ONCE);
}

#[test]
fn a_uuid_no_device_has_is_not_found() {
    let w = observed! { observer: Watch::family("nvml") };
    let lib = lib!(w);
    let Ok(session) = Session::start(&lib) else {
        return absent("no NVIDIA driver is loaded");
    };
    let missing = session
        .device(&lib, [0xa5; 16])
        .expect_err("no such device");
    assert_eq!(missing.code(), nvmlReturn_t::NOT_FOUND);
    assert_eq!(
        missing.to_string(),
        "nvml.nvmlDeviceGetHandleByUUID answered NVML_ERROR_NOT_FOUND"
    );
}

#[test]
fn a_refused_start_undoes_nothing() {
    let watch = Watch::family("nvml");
    let w = observed! { observer: watch.clone() };
    let lib = lib!(w);
    watch.refuse_next("nvml.nvmlInit_v2", "DRIVER_NOT_LOADED");
    let refused = Session::start(&lib).expect_err("refused");
    assert_eq!(refused.code(), nvmlReturn_t::DRIVER_NOT_LOADED);
    assert_eq!(watch.of("nvml.nvmlShutdown").entered, 0);
}

/// The library's line of a status report.
#[test]
fn the_library_is_reported() {
    let status = devlib_nvml::status(&worldports_host::Host);
    println!("{status}");
    assert_eq!(status.library(), "Nvml");
}
