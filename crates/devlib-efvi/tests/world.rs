//! `ef_vi` in a world that has it: a loader over a table of Rust functions stands for the
//! library, since this machine has none. Its driver-interface digest is read and reported, a
//! table resolves, and a string that is no digest is the unread version, never a refusal.

use core::ffi::{CStr, c_char, c_int, c_void};

use devlib::LoadError;
use devlib::test_util::TableLoader;
use devlib_efvi::Efvi;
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

/// `const char* ef_vi_driver_interface_str(void)`: an md5, as 32 hex digits.
unsafe extern "C" fn interface() -> *const c_char {
    c"00112233445566778899aabbccddeeff".as_ptr()
}

/// A string that is no digest.
unsafe extern "C" fn garbled() -> *const c_char {
    c"not a digest".as_ptr()
}

extern "C" fn open_driver() -> c_int {
    6
}

#[devlib::table(library = Efvi)]
struct Driver {
    ef_driver_open: unsafe extern "C" fn() -> c_int,
}

fn world(version: unsafe extern "C" fn() -> *const c_char, open: bool) -> impl World {
    let mut exports = vec![(c"ef_vi_driver_interface_str", version as *const c_void)];
    if open {
        exports.push((c"ef_driver_open", open_driver as *const c_void));
    }
    // SAFETY: each function has the signature ef_vi's declaration and `Driver` give it.
    unsafe { one(c"libciul.so.1", &exports) }
}

#[test]
fn efvi_reads_its_interface_digest_and_resolves() {
    let w = world(interface, true);
    assert_eq!(
        Efvi::open(&w).expect("report only").version().to_string(),
        "00112233445566778899aabbccddeeff"
    );
    let driver = Driver::resolve(&w).expect("bound");
    // SAFETY: `open_driver` takes no argument.
    assert_eq!(unsafe { (driver.ef_driver_open)() }, 6);
    assert_eq!(
        Driver::resolve(&world(interface, false)).map(|_| ()),
        Err(LoadError::NotOffered {
            library: "Efvi",
            symbol: Some("ef_driver_open")
        })
    );
}

/// Report only: a string that is no digest is the unread version, and the table resolves.
#[test]
fn efvis_garbled_digest_is_found_unread() {
    let w = world(garbled, true);
    let efvi = Efvi::open(&w).expect("report only: found, never refused");
    assert_eq!(efvi.version().to_string(), "unknown");
    assert!(Driver::resolve(&w).is_ok());
}
