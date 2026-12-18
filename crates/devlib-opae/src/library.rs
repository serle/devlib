//! The library itself: report only, its version read from the structure one function fills.

use core::ffi::{c_int, c_void};
use core::ptr::NonNull;

use worldports::{LibraryCall, Stateless, World, WorldExt};

use devlib::decl::call::failed;
use devlib::decl::read::{Reader, UNREAD};
use devlib::library;
use devlib::{LoadError, Status, Version};

library! {
    /// OPAE's C library, `libopae-c.so.2`: reported, never checked, never resolved.
    name: Opae,
    sonames: ["libopae-c.so.2"],
    version: {
        function: "fpgaGetOPAECVersion",
        read: VersionStruct,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: report,
}

/// `fpga_version` (`opae/types.h`).
#[repr(C)]
#[derive(Default)]
struct FpgaVersion {
    major: u8,
    minor: u8,
    patch: u16,
}

/// `fpga_result fpgaGetOPAECVersion(fpga_version*)`, `FPGA_OK` (0) for success.
#[derive(Debug)]
pub enum VersionStruct {}

impl Reader for VersionStruct {
    type Returned = c_int;
    const SHAPE: Version = Version::release("0");

    unsafe fn read<C, W>(w: &W, f: NonNull<c_void>) -> Result<Version, LoadError>
    where
        C: LibraryCall<Handle = (), Returned = c_int, Fails: Stateless>,
        W: World,
    {
        type Get = unsafe extern "C" fn(*mut FpgaVersion) -> c_int;
        // SAFETY: the caller's contract: `f` is the looked-up definition of the name this reader
        // reads, of this signature, as `Loader`'s `# Safety` promises of every address it answers.
        let f = unsafe { core::mem::transmute::<NonNull<c_void>, Get>(f) };
        let mut v = FpgaVersion::default();
        let out = &raw mut v;
        let status = w.call::<C>(()).run(
            // SAFETY: `f` writes one `fpga_version` through its argument, a live local of that
            // layout.
            #[inline(always)]
            || unsafe { f(out) },
        );
        failed::<C>(&status)?;
        Version::from_parts(&[v.major.into(), v.minor.into(), v.patch.into()]).ok_or(UNREAD)
    }
}

/// Binds OPAE in world `w` and returns what it was found as: its line of a status
/// report.
///
/// The library's own calls while it opens are told to `w`. A program over several families
/// lists them in one report, `devlib::report::<(Opae, ..)>(&w)`.
#[must_use]
pub fn status(w: &impl World) -> Status {
    devlib::status::<Opae>(w)
}
