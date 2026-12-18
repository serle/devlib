//! XRT in a world that has it: a loader over a table of Rust functions stands for the
//! library, since this machine has none. Its version code is unpacked, a table resolves, and
//! a release below the declaration's own row is refused.

use core::ffi::{CStr, c_int, c_uint, c_void};

use devlib::test_util::TableLoader;
use devlib::{LoadError, Version};
use devlib_xrt::Xrt;
use worldports::World;
use worldports_host::parts;

/// A world over one library, `soname`, exporting `exports`.
///
/// # Safety
///
/// As [`TableLoader::library`]'s: each function has the signature devlib reads or calls it at.
unsafe fn one(soname: &'static CStr, exports: &[(&CStr, *const c_void)]) -> impl World + use<> {
    // SAFETY: the caller's contract.
    parts! { loader: unsafe { TableLoader::new().library(soname, exports) } }
}

/// `unsigned xrtVersionCode(void)`: 2.17.
unsafe extern "C" fn v2_17() -> c_uint {
    (2 << 16) | 17
}

/// 2.15, below the declaration's own 2.16 row.
unsafe extern "C" fn v2_15() -> c_uint {
    (2 << 16) | 15
}

extern "C" fn open_device() -> c_int {
    5
}

#[devlib::table(library = Xrt)]
struct Device {
    xrtDeviceOpen: unsafe extern "C" fn() -> c_int,
}

fn world(version: unsafe extern "C" fn() -> c_uint, device: bool) -> impl World {
    let mut exports = vec![(c"xrtVersionCode", version as *const c_void)];
    if device {
        exports.push((c"xrtDeviceOpen", open_device as *const c_void));
    }
    // SAFETY: each function has the signature XRT's declaration and `Device` give it.
    unsafe { one(c"libxrt_coreutil.so.2", &exports) }
}

#[test]
fn xrt_unpacks_its_version_code_and_resolves() {
    let w = world(v2_17, true);
    assert_eq!(
        Xrt::open(&w).expect("2.17").version(),
        Version::release("2.17")
    );
    let device = Device::resolve(&w).expect("bound");
    // SAFETY: `open_device` takes no argument.
    assert_eq!(unsafe { (device.xrtDeviceOpen)() }, 5);
    assert_eq!(
        Device::resolve(&world(v2_17, false)).map(|_| ()),
        Err(LoadError::NotOffered {
            library: "Xrt",
            symbol: Some("xrtDeviceOpen")
        })
    );
}

#[test]
fn xrt_below_its_own_row_is_too_old() {
    assert!(matches!(
        Xrt::open(&world(v2_15, true)),
        Err(LoadError::DriverTooOld { library: "Xrt", found, required, .. })
            if found == Version::release("2.15") && required == Version::release("2.16")
    ));
}
