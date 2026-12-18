//! NVSHMEM in a world that has it: a loader over a table of Rust functions stands for the
//! library, since this machine has none. Its release is read as three numbers, a table
//! resolves, and a release below a table's row is refused.

use core::ffi::{CStr, c_int, c_void};

use devlib::test_util::TableLoader;
use devlib::{LoadError, Version};
use devlib_nvshmem::Nvshmem;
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

/// `void nvshmemx_vendor_get_version_info(int*, int*, int*)`, of NVSHMEM 3.2.5.
unsafe extern "C" fn v3_2_5(major: *mut c_int, minor: *mut c_int, patch: *mut c_int) {
    // SAFETY: devlib's reader passes three live `int`s.
    unsafe { major.write(3) };
    // SAFETY: as above.
    unsafe { minor.write(2) };
    // SAFETY: as above.
    unsafe { patch.write(5) };
}

/// Of 2.10.0, below the declaration's own 2.11.0 row.
unsafe extern "C" fn v2_10_0(major: *mut c_int, minor: *mut c_int, patch: *mut c_int) {
    // SAFETY: as above.
    unsafe { major.write(2) };
    // SAFETY: as above.
    unsafe { minor.write(10) };
    // SAFETY: as above.
    unsafe { patch.write(0) };
}

extern "C" fn my_pe() -> c_int {
    0
}

#[devlib::table(library = Nvshmem, requires("nvshmem:pe" = Version::release("3.0")))]
struct Pe {
    nvshmem_my_pe: unsafe extern "C" fn() -> c_int,
}

fn world(
    version: unsafe extern "C" fn(*mut c_int, *mut c_int, *mut c_int),
    pe: bool,
) -> impl World {
    let mut exports = vec![(
        c"nvshmemx_vendor_get_version_info",
        version as *const c_void,
    )];
    if pe {
        exports.push((c"nvshmem_my_pe", my_pe as *const c_void));
    }
    // SAFETY: each function has the signature NVSHMEM's declaration and `Pe` give it.
    unsafe { one(c"libnvshmem_host.so", &exports) }
}

#[test]
fn nvshmem_reads_its_triple_and_resolves() {
    let w = world(v3_2_5, true);
    assert_eq!(
        Nvshmem::open(&w).expect("3.2.5").version(),
        Version::release("3.2.5")
    );
    let pe = Pe::resolve(&w).expect("3.2.5 meets 3.0");
    // SAFETY: `my_pe` takes no argument.
    assert_eq!(unsafe { (pe.nvshmem_my_pe)() }, 0);
    assert_eq!(
        Pe::resolve(&world(v3_2_5, false)).map(|_| ()),
        Err(LoadError::NotOffered {
            library: "Nvshmem",
            symbol: Some("nvshmem_my_pe")
        })
    );
}

#[test]
fn nvshmem_below_the_tables_row_is_too_old() {
    assert!(matches!(
        Nvshmem::open(&world(v2_10_0, true)),
        Err(LoadError::DriverTooOld { library: "Nvshmem", found, required, .. })
            if found == Version::release("2.10.0") && required == Version::release("3.0")
    ));
}
