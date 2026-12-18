//! OPAE in a world that has it: a loader over a table of Rust functions stands for the
//! library, since this machine has none. Its version structure is read and reported, and a
//! failing version call is the unread version, never a refusal.

use core::ffi::{CStr, c_int, c_void};

use devlib::Version;
use devlib::test_util::TableLoader;
use devlib_opae::Opae;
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

/// `fpga_version` (`opae/types.h`).
#[repr(C)]
struct FpgaVersion {
    major: u8,
    minor: u8,
    patch: u16,
}

/// `fpga_result fpgaGetOPAECVersion(fpga_version*)`: 2.14.1, `FPGA_OK`.
unsafe extern "C" fn v2_14_1(v: *mut FpgaVersion) -> c_int {
    // SAFETY: devlib's reader passes a live `fpga_version`.
    unsafe {
        v.write(FpgaVersion {
            major: 2,
            minor: 14,
            patch: 1,
        })
    };
    0
}

/// The call failing: `FPGA_EXCEPTION`, nothing written.
unsafe extern "C" fn failing(_: *mut FpgaVersion) -> c_int {
    6
}

fn world(version: unsafe extern "C" fn(*mut FpgaVersion) -> c_int) -> impl World {
    // SAFETY: `version` has the signature OPAE's declaration reads it at.
    unsafe {
        one(
            c"libopae-c.so.2",
            &[(c"fpgaGetOPAECVersion", version as *const c_void)],
        )
    }
}

#[test]
fn opae_reads_its_version_struct_and_reports_it() {
    let opae = Opae::open(&world(v2_14_1)).expect("report only: any version binds");
    assert_eq!(opae.version(), Version::release("2.14.1"));
    assert!(opae.floor().is_none(), "never checked");
}

/// Report only, so never refused: a call that fails is the unread version.
#[test]
fn opaes_failing_version_call_is_found_unread() {
    let opae = Opae::open(&world(failing)).expect("report only: found, never refused");
    assert_eq!(opae.version().to_string(), "unknown");
}
