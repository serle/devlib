//! Kernel-side floors: a device's firmware against its family's floor, on one library's route.
//!
//! A device's family is its PCI identity (vendor and device id, or for an out-of-tree driver its
//! name), read from sysfs. Each family's rows name the route they belong to and the reader they
//! are read through: an RDMA device's `fw_ver`, or a network interface's ethtool
//! `firmware-version` (`ETHTOOL_GDRVINFO`, which needs no privilege). A family with no row on
//! the route, and a device of no known family, check nothing.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use worldports::{Fs, Net, World};

use crate::report::DeviceLine;
use crate::{Library, LoadError, Status, Version};

/// A device the caller names: an RDMA device (`mlx5_0`) or a network interface (`ens2f0np0`).
#[derive(Clone, Debug)]
pub struct Device {
    name: String,
    reader: Reader,
}

/// How a device's firmware is read: the constructor the caller chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reader {
    /// `/sys/class/infiniband/<dev>/fw_ver`.
    Rdma,
    /// The interface's ethtool `firmware-version`.
    Netdev,
}

/// What a row compares against the floor.
#[derive(Clone, Copy, Debug)]
enum Reading {
    /// The device's firmware, the first word of what its reader gives.
    Firmware,
    /// The loaded Onload driver's version, `/proc/driver/onload/version`.
    Onload,
}

/// One firmware floor: a family's, on one library's route, read through the readers listed.
#[derive(Debug)]
struct Row {
    /// The declaration name of the library whose route needs it (`"Dpdk"`).
    route: &'static str,
    readers: &'static [Reader],
    reading: Reading,
    floor: Version,
    /// The refusal's `library` when the device was named through a reader this row is not read
    /// through: the component, and the constructor that reads it.
    elsewhere: &'static str,
}

/// A device family and its floors.
#[derive(Debug)]
struct Family {
    name: &'static str,
    /// The refusal's `library`: the component (`"ConnectX-6 Lx firmware"`).
    component: &'static str,
    vendor: u16,
    devices: &'static [u16],
    /// An out-of-tree driver that names the family by itself.
    driver: Option<&'static str>,
    rows: &'static [Row],
}

const MELLANOX: u16 = 0x15b3;
const INTEL: u16 = 0x8086;
const SOLARFLARE: u16 = 0x1924;
const XILINX: u16 = 0x10ee;

/// The mlx5 PMD's ConnectX floor (DPDK 25.11's mlx5 guide), read through either reader: a
/// ConnectX netdev's ethtool firmware is its `fw_ver`.
const fn connectx(floor: &str) -> Row {
    Row {
        route: "Dpdk",
        readers: &[Reader::Rdma, Reader::Netdev],
        reading: Reading::Firmware,
        floor: Version::release(floor),
        elsewhere: "ConnectX firmware",
    }
}

/// The ice PMD's E810 floor for DPDK 25.11: the NVM, the first word of ethtool's
/// `firmware-version`. The E810's RDMA device (`irdma`) gives its own firmware in `fw_ver`,
/// not the NVM, so only the netdev reads it, before the port is bound to `vfio-pci`.
const E810_NVM: Row = Row {
    route: "Dpdk",
    readers: &[Reader::Netdev],
    reading: Reading::Firmware,
    // DPDK's ice table writes "4.9"; ethtool prints the NVM as `%x.%02x`, so that is 4.90.
    floor: Version::release("4.90"),
    elsewhere: "E810 NVM, read through Device::netdev",
};

/// Onload's floor for an sfc family on `ef_vi`'s route.
const fn onload(floor: &str) -> Row {
    Row {
        route: "Efvi",
        readers: &[Reader::Netdev],
        reading: Reading::Onload,
        floor: Version::release(floor),
        elsewhere: "Onload, read through Device::netdev",
    }
}

/// The firmware rows.
static FAMILIES: &[Family] = &[
    Family {
        name: "ConnectX-6 Lx",
        component: "ConnectX-6 Lx firmware",
        vendor: MELLANOX,
        devices: &[0x101f],
        driver: None,
        rows: &[connectx("26.27.0090")],
    },
    Family {
        name: "ConnectX-6 Dx",
        component: "ConnectX-6 Dx firmware",
        vendor: MELLANOX,
        devices: &[0x101d],
        driver: None,
        rows: &[connectx("22.27.0090")],
    },
    Family {
        name: "ConnectX-7",
        component: "ConnectX-7 firmware",
        vendor: MELLANOX,
        devices: &[0x1021],
        driver: None,
        rows: &[connectx("28.33.2028")],
    },
    Family {
        name: "E810",
        component: "E810 NVM",
        vendor: INTEL,
        // E810-C backplane, QSFP and SFP; E810-XXV backplane, QSFP and SFP.
        devices: &[0x1591, 0x1592, 0x1593, 0x1599, 0x159a, 0x159b],
        driver: None,
        rows: &[E810_NVM],
    },
    Family {
        name: "X3",
        component: "Onload (X3)",
        vendor: XILINX,
        devices: &[],
        driver: Some("xilinx_efct"),
        rows: &[onload("8.0.1.39")],
    },
    Family {
        name: "X4",
        component: "Onload (X4)",
        vendor: SOLARFLARE,
        devices: &[0x0c03],
        driver: None,
        rows: &[onload("9.1.0.24")],
    },
];

/// What sysfs and the reader say about a device.
#[derive(Debug)]
struct Seen {
    family: Option<&'static Family>,
    /// The first word of the reader's firmware string, as a release; `None` if it is not one.
    firmware: Option<Version>,
}

impl Device {
    /// An RDMA device (`mlx5_0`), its firmware read through `/sys/class/infiniband/<dev>/fw_ver`.
    #[must_use]
    pub fn rdma(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            reader: Reader::Rdma,
        }
    }

    /// A network interface (`ens2f0np0`), its firmware read through ethtool.
    #[must_use]
    pub fn netdev(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            reader: Reader::Netdev,
        }
    }

    /// Refuses a device below its family's floor on `L`'s route, read in world `w` (its sysfs
    /// files, ethtool and `/proc`): only `L`'s firmware rows
    /// apply, and on a route with none, or for a family with none on it, nothing is checked.
    /// The verdict of [`status`](Self::status), from the same one reading.
    ///
    /// # Errors
    ///
    /// `DriverTooOld`, its `library` the component and its `capability` the family;
    /// `NotOffered` when the device, or the driver a row reads, is absent (for an absent
    /// device, its `library` names the device: `"RDMA device mlx5_0"`); `Mismatch` when the
    /// firmware does not parse, or the row is read through the other constructor.
    pub fn check<L: Library>(&self, w: &impl World) -> Result<(), LoadError> {
        self.status::<L>(w).outcome()
    }

    /// The device's status on `L`'s route in `w`, its verdict in `outcome()`: sysfs and the reader
    /// are read once, so the line and the verdict agree. Its `rows()` and `resolved()` are empty
    /// and its `floor()` is `None`: the family's floor is in the line and in the outcome's
    /// refusal.
    #[must_use]
    pub fn status<L: Library>(&self, w: &impl World) -> Status {
        self.status_on(w, L::DECL.name)
    }

    /// The device's status on the route of the library named `route` (`"Dpdk"`).
    fn status_on(&self, w: &impl World, route: &'static str) -> Status {
        let seen = match self.seen(w) {
            Ok(seen) => seen,
            Err(e) => {
                let line = DeviceLine {
                    name: self.name.clone(),
                    found: None,
                    floor: None,
                    vacuous: None,
                };
                let library = match e {
                    LoadError::NotOffered { library, .. } => library,
                    _ => self.generic(),
                };
                return Status::device(library, Err(e), line);
            }
        };
        let outcome = rows_on(&seen, route).try_for_each(|row| self.check_row(w, &seen, row));
        let row = rows_on(&seen, route).next();
        let found = match row {
            Some(row) if row.readers.contains(&self.reader) => self.reading(w, &seen, row).ok(),
            _ => seen.firmware,
        };
        let vacuous = match (row, seen.family) {
            (Some(_), _) => None,
            (None, Some(family)) if FAMILIES.iter().any(|f| has_route(f, route)) => Some(format!(
                "no firmware rows for {} on {route}'s route",
                family.name
            )),
            (None, None) if FAMILIES.iter().any(|f| has_route(f, route)) => Some(format!(
                "no firmware rows for this device on {route}'s route"
            )),
            (None, _) => Some(format!("no firmware rows on {route}'s route")),
        };
        let family = seen.family;
        let line = DeviceLine {
            name: self.name.clone(),
            found,
            floor: row.zip(family).map(|(r, f)| (r.floor, f.name)),
            vacuous,
        };
        Status::device(
            family.map_or_else(|| self.generic(), |f| f.component),
            outcome,
            line,
        )
    }

    /// The component a device of no known family is reported as.
    fn generic(&self) -> &'static str {
        match self.reader {
            Reader::Rdma => "RDMA device",
            Reader::Netdev => "network interface",
        }
    }

    /// The device's sysfs directory.
    fn dir(&self) -> PathBuf {
        let class = match self.reader {
            Reader::Rdma => "/sys/class/infiniband",
            Reader::Netdev => "/sys/class/net",
        };
        Path::new(class).join(&self.name)
    }

    /// Reads the device's family and firmware: an absent device's refusal names it.
    fn seen(&self, w: &impl World) -> Result<Seen, LoadError> {
        #[cfg(test)]
        tests::READS.with(|r| r.set(r.get() + 1));
        let dir = self.dir();
        // A name with a separator would read another directory. `metadata` follows the class
        // directory's link, as `Path::exists` does.
        if self.name.is_empty() || self.name.contains('/') || w.fs().metadata(&dir).is_err() {
            return Err(LoadError::NotOffered {
                library: interned(format!("{} {}", self.generic(), self.name)),
                symbol: None,
            });
        }
        let firmware = match self.reader {
            Reader::Rdma => w.fs().read_to_string(dir.join("fw_ver")).ok(),
            Reader::Netdev => ethtool_firmware(w, &self.name),
        };
        Ok(Seen {
            family: family(w, &dir.join("device")),
            firmware: firmware.as_deref().and_then(first_release),
        })
    }

    /// The value a row compares against the floor.
    fn reading(&self, w: &impl World, seen: &Seen, row: &Row) -> Result<Version, LoadError> {
        let component = seen.family.map_or(self.generic(), |f| f.component);
        match row.reading {
            Reading::Firmware => seen.firmware.ok_or(LoadError::Mismatch {
                library: component,
                found: Version::unknown(),
                expected: row.floor,
                symbol: None,
            }),
            Reading::Onload => onload_version(w).ok_or(LoadError::NotOffered {
                library: component,
                symbol: None,
            }),
        }
    }

    fn check_row(&self, w: &impl World, seen: &Seen, row: &Row) -> Result<(), LoadError> {
        if !row.readers.contains(&self.reader) {
            return Err(LoadError::Mismatch {
                library: row.elsewhere,
                found: seen.firmware.unwrap_or(Version::unknown()),
                expected: row.floor,
                symbol: None,
            });
        }
        let found = self.reading(w, seen, row)?;
        if found.meets(row.floor) {
            return Ok(());
        }
        let family = seen.family.map_or(self.generic(), |f| f.name);
        Err(LoadError::DriverTooOld {
            library: seen.family.map_or(self.generic(), |f| f.component),
            found,
            required: row.floor,
            capability: family,
            consumer: "devlib",
        })
    }
}

/// A device's refusal text as the `&'static str` a `LoadError` carries: each distinct text is
/// kept once for the life of the process, so the memory held is bounded by the devices the
/// process names, not by how often it checks them.
fn interned(text: String) -> &'static str {
    static TEXTS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut texts = TEXTS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(kept) = texts.iter().find(|t| **t == text) {
        return kept;
    }
    let kept: &'static str = Box::leak(text.into_boxed_str());
    texts.push(kept);
    kept
}

/// Whether a family has a row on the route.
fn has_route(family: &Family, route: &str) -> bool {
    family.rows.iter().any(|r| r.route == route)
}

/// The rows of the device's family on `L`'s route.
fn rows_on(seen: &Seen, route: &'static str) -> impl Iterator<Item = &'static Row> {
    seen.family
        .into_iter()
        .flat_map(|f| f.rows)
        .filter(move |r| r.route == route)
}

/// The family of the PCI function at `pci` (a device's `device` link in sysfs).
fn family(w: &impl World, pci: &Path) -> Option<&'static Family> {
    let id = |file: &str| {
        let text = w.fs().read_to_string(pci.join(file)).ok()?;
        u16::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
    };
    let driver = w.fs().read_link(pci.join("driver")).ok();
    let driver = driver
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|d| d.to_str());
    let (vendor, device) = (id("vendor"), id("device"));
    FAMILIES.iter().find(|f| match f.driver {
        Some(name) => driver == Some(name),
        None => vendor == Some(f.vendor) && device.is_some_and(|d| f.devices.contains(&d)),
    })
}

/// The first word of a firmware string as a release: `26.38.1002 (MT_0000000531)` is
/// 26.38.1002, and `4.40 0x8001c967 1.3534.0` is 4.40.
fn first_release(text: &str) -> Option<Version> {
    Version::parse_release(text.split_whitespace().next()?)
}

/// The loaded Onload driver's version (`onload_version:` in `/proc/driver/onload/version`).
fn onload_version(w: &impl World) -> Option<Version> {
    let text = w.fs().read_to_string("/proc/driver/onload/version").ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix("onload_version:"))
        .and_then(first_release)
}

/// The interface's ethtool `firmware-version`, what `ethtool -i` prints, asked of the world's
/// system calls (`ETHTOOL_GDRVINFO`); `None` when the interface or the call answers nothing.
fn ethtool_firmware(w: &impl World, name: &str) -> Option<String> {
    let info = w.net().ethtool_drvinfo(name).ok()?;
    let text = info.fw_version.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use worldports::{Fs, World};
    use worldports_host::{Parts, parts};

    use super::{Device, FAMILIES, Family, Seen, first_release};
    use crate::mem_fs::MemFs;
    use crate::{LoadError, Version};

    /// A world whose files are `fs`, every other part `Host`'s.
    fn world(fs: MemFs) -> Parts<worldports_host::SystemClock, MemFs> {
        parts! { fs: fs }
    }

    thread_local! {
        /// How many times this thread read a device's sysfs and firmware.
        pub(super) static READS: Cell<usize> = const { Cell::new(0) };
    }

    #[test]
    fn a_status_reads_the_device_once_for_its_line_and_its_verdict() {
        let w = world(MemFs::default());
        let device = Device::rdma("devlib-no-such-device");
        READS.with(|r| r.set(0));
        let status = device.status::<crate::fixtures::FxTick>(&w);
        assert_eq!(
            READS.with(Cell::get),
            1,
            "one reading for the line and the verdict"
        );
        assert_eq!(
            status.outcome(),
            Err(LoadError::NotOffered {
                library: "RDMA device devlib-no-such-device",
                symbol: None
            })
        );
        assert_eq!(
            device.check::<crate::fixtures::FxTick>(&w),
            status.outcome()
        );
    }

    #[test]
    fn a_family_is_its_vendor_and_device_both() {
        let ids = |vendor: &str, device: &str| {
            let w = world(
                MemFs::default()
                    .file("/pci/vendor", &format!("{vendor}\n"))
                    .file("/pci/device", &format!("{device}\n")),
            );
            super::family(&w, "/pci".as_ref()).map(|f| f.name)
        };
        assert_eq!(ids("0x15b3", "0x101f"), Some("ConnectX-6 Lx"));
        assert_eq!(
            ids("0x8086", "0x101f"),
            None,
            "ConnectX-6 Lx's device id under another vendor is no ConnectX"
        );
        assert_eq!(ids("0x8086", "0x159b"), Some("E810"));
        assert_eq!(
            ids("0x15b3", "0x159b"),
            None,
            "nor is an E810's under Mellanox's"
        );
    }

    fn family(name: &str) -> &'static Family {
        FAMILIES.iter().find(|f| f.name == name).expect("listed")
    }

    /// A device of `family` whose reader gave `firmware`, checked against its first row.
    fn check(device: &Device, family_name: &str, firmware: &str) -> Result<(), LoadError> {
        let family = family(family_name);
        let seen = Seen {
            family: Some(family),
            firmware: first_release(firmware),
        };
        device.check_row(&world(MemFs::default()), &seen, &family.rows[0])
    }

    #[test]
    fn a_connectx_netdevs_ethtool_firmware_is_its_firmware() {
        let netdev = Device::netdev("ens2f0np0");
        assert_eq!(
            check(&netdev, "ConnectX-6 Lx", "26.38.1002 (MT_0000000531)"),
            Ok(())
        );
        assert_eq!(
            check(&netdev, "ConnectX-6 Lx", "26.10.1000 (MT_0000000531)"),
            Err(LoadError::DriverTooOld {
                library: "ConnectX-6 Lx firmware",
                found: Version::release("26.10.1000"),
                required: Version::release("26.27.0090"),
                capability: "ConnectX-6 Lx",
                consumer: "devlib",
            })
        );
        assert_eq!(
            check(&Device::rdma("mlx5_0"), "ConnectX-6 Lx", "26.38.1002"),
            Ok(())
        );
    }

    #[test]
    fn an_e810s_rdma_firmware_is_not_its_nvm() {
        // irdma's `fw_ver` (1.71, say) is the RDMA firmware, not the NVM.
        assert_eq!(
            check(&Device::rdma("irdma0"), "E810", "1.71"),
            Err(LoadError::Mismatch {
                library: "E810 NVM, read through Device::netdev",
                found: Version::release("1.71"),
                expected: Version::release("4.90"),
                symbol: None,
            })
        );
        assert_eq!(
            check(
                &Device::netdev("ens1f0"),
                "E810",
                "4.90 0x8001f2a1 1.3534.0"
            ),
            Ok(())
        );
    }

    #[test]
    fn a_firmware_string_reads_its_first_word() {
        assert_eq!(
            first_release("26.38.1002 (MT_0000000531)"),
            Some(Version::release("26.38.1002"))
        );
        assert_eq!(
            first_release("4.40 0x8001c967 1.3534.0"),
            Some(Version::release("4.40"))
        );
        assert_eq!(first_release("1.71\n"), Some(Version::release("1.71")));
        assert_eq!(first_release("N/A"), None);
        assert_eq!(first_release(""), None);
    }

    #[test]
    fn an_e810_nvm_compares_in_ethtools_form() {
        let floor = FAMILIES
            .iter()
            .find(|f| f.name == "E810")
            .expect("listed")
            .rows[0]
            .floor;
        let old = first_release("4.40 0x8001c967 1.3534.0").expect("a release");
        assert_eq!(old, Version::release("4.40"));
        assert!(
            !old.meets(floor),
            "NVM 4.40 is below DPDK's 4.9, ethtool's 4.90"
        );
        let new = first_release("4.90 0x8001f2a1 1.3534.0").expect("a release");
        assert!(new.meets(floor));
    }

    /// An X4 port, `ens9`, and its RDMA device, `x4_0` (firmware 2.3.0), with Onload `onload`
    /// loaded.
    fn x4(onload: &str) -> MemFs {
        MemFs::default()
            .file("/sys/devices/pci0/0000:09:00.0/vendor", "0x1924\n")
            .file("/sys/devices/pci0/0000:09:00.0/device", "0x0c03\n")
            .link(
                "/sys/class/net/ens9/device",
                "/sys/devices/pci0/0000:09:00.0",
            )
            .link(
                "/sys/class/infiniband/x4_0/device",
                "/sys/devices/pci0/0000:09:00.0",
            )
            .file("/sys/class/infiniband/x4_0/fw_ver", "2.3.0\n")
            .file(
                "/proc/driver/onload/version",
                &format!("onload_product: Onload\nonload_version: {onload}\n"),
            )
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "a netdev asks Host's system calls for ethtool, which Miri does not run"
    )]
    fn a_line_prints_the_reading_its_row_compares_through_the_rows_reader_only() {
        let w = world(x4("9.1.0.30"));
        let netdev = Device::netdev("ens9").status_on(&w, "Efvi");
        assert_eq!(netdev.outcome(), Ok(()));
        assert!(
            netdev.to_string().contains("found 9.1.0.30"),
            "the netdev's row reads Onload: {netdev}"
        );
        let rdma = Device::rdma("x4_0").status_on(&w, "Efvi");
        assert!(
            rdma.to_string()
                .starts_with(&format!("{:<16}  found 2.3.0", "x4_0 firmware")),
            "the RDMA device is not the row's reader, so its line is its own firmware: {rdma}"
        );
        assert!(matches!(
            rdma.outcome(),
            Err(LoadError::Mismatch {
                library: "Onload, read through Device::netdev",
                ..
            })
        ));
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "a netdev asks Host's system calls for ethtool, which Miri does not run"
    )]
    fn onloads_version_is_read_from_proc_through_the_world() {
        let check = |onload: &str| {
            Device::netdev("ens9")
                .status_on(&world(x4(onload)), "Efvi")
                .outcome()
        };
        assert_eq!(check("9.1.0.24"), Ok(()));
        assert_eq!(
            check("9.0.2.140"),
            Err(LoadError::DriverTooOld {
                library: "Onload (X4)",
                found: Version::release("9.0.2.140"),
                required: Version::release("9.1.0.24"),
                capability: "X4",
                consumer: "devlib",
            })
        );
        let unloaded =
            world(x4("9.1.0.24").file("/proc/driver/onload/version", "onload_product: Onload\n"));
        assert_eq!(
            Device::netdev("ens9")
                .status_on(&unloaded, "Efvi")
                .outcome(),
            Err(LoadError::NotOffered {
                library: "Onload (X4)",
                symbol: None
            })
        );
    }

    #[test]
    fn a_device_of_no_family_says_whether_its_route_has_rows() {
        let w = world(MemFs::default().file("/sys/class/infiniband/odd_0/fw_ver", "1.0\n"));
        let line = |route| Device::rdma("odd_0").status_on(&w, route).to_string();
        assert!(
            line("Dpdk").ends_with("no firmware rows for this device on Dpdk's route"),
            "{}",
            line("Dpdk")
        );
        assert!(
            line("FxTick").ends_with("no firmware rows on FxTick's route"),
            "{}",
            line("FxTick")
        );
    }

    #[test]
    fn a_name_with_a_separator_is_no_device_even_where_its_path_exists() {
        let w = world(x4("9.1.0.24"));
        assert!(
            w.fs()
                .metadata("/sys/class/infiniband/x4_0/../x4_0")
                .is_ok(),
            "the path the name would read exists"
        );
        assert_eq!(
            Device::rdma("x4_0/../x4_0").check::<crate::fixtures::FxTick>(&w),
            Err(LoadError::NotOffered {
                library: "RDMA device x4_0/../x4_0",
                symbol: None
            })
        );
    }

    #[test]
    fn the_floors_are_the_spec_table() {
        let floor = |name: &str| {
            let f = FAMILIES.iter().find(|f| f.name == name).expect("listed");
            (f.rows[0].route, f.rows[0].floor.to_string())
        };
        assert_eq!(floor("ConnectX-6 Lx"), ("Dpdk", "26.27.0090".to_owned()));
        assert_eq!(floor("ConnectX-6 Dx"), ("Dpdk", "22.27.0090".to_owned()));
        assert_eq!(floor("ConnectX-7"), ("Dpdk", "28.33.2028".to_owned()));
        assert_eq!(floor("E810"), ("Dpdk", "4.90".to_owned()));
        assert_eq!(floor("X3"), ("Efvi", "8.0.1.39".to_owned()));
        assert_eq!(floor("X4"), ("Efvi", "9.1.0.24".to_owned()));
    }
}
