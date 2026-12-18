//! The library itself: the C API's version code, since the C++ API's names are mangled.

use core::ffi::{c_uint, c_void};
use core::ptr::NonNull;

use worldports::{LibraryCall, Stateless, World, WorldExt};

use devlib::decl::read::{Reader, UNREAD};
use devlib::library;
use devlib::{LoadError, Status, Version};

library! {
    /// XRT's core utilities, `libxrt_coreutil.so.2`.
    name: Xrt,
    sonames: ["libxrt_coreutil.so.2"],
    version: {
        function: "xrtVersionCode",
        read: Code,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: minimum,
    resolve: dlsym,
    // the version function is new in 2.16
    requires: [{ capability: "xrt:version", required: { release: "2.16" } }],
}

/// The release a version code stands for, `major.minor`.
fn unpack(code: c_uint) -> Option<Version> {
    Version::from_parts(&[code >> 16, code & 0xffff])
}

/// `unsigned int xrtVersionCode(void)`: the major shifted left 16 bits, plus the minor
/// (`xrt_version.h`).
#[derive(Debug)]
pub enum Code {}

impl Reader for Code {
    type Returned = c_uint;
    const SHAPE: Version = Version::release("0");

    unsafe fn read<C, W>(w: &W, f: NonNull<c_void>) -> Result<Version, LoadError>
    where
        C: LibraryCall<Handle = (), Returned = c_uint, Fails: Stateless>,
        W: World,
    {
        // SAFETY: the caller's contract: `f` is the looked-up definition of the name this reader
        // reads, of this signature, as `Loader`'s `# Safety` promises of every address it answers.
        let f =
            unsafe { core::mem::transmute::<NonNull<c_void>, unsafe extern "C" fn() -> c_uint>(f) };
        let code = w.call::<C>(()).run(
            // SAFETY: it takes no argument.
            #[inline(always)]
            || unsafe { f() },
        );
        unpack(code).ok_or(UNREAD)
    }
}

/// Binds XRT in world `w` and returns what it was found as: its line of a status
/// report.
///
/// The library's own calls while it opens are told to `w`. A program over several families
/// lists them in one report, `devlib::report::<(Xrt, ..)>(&w)`.
#[must_use]
pub fn status(w: &impl World) -> Status {
    devlib::status::<Xrt>(w)
}

#[cfg(test)]
mod tests {
    use super::unpack;
    use devlib::Version;

    #[test]
    fn a_version_code_unpacks_to_major_and_minor() {
        assert_eq!(unpack((2 << 16) | 16), Some(Version::release("2.16")));
    }
}
