//! The library itself and its version function, callable before `nvmlInit_v2`.

use core::ffi::{c_char, c_int, c_uint, c_void};
use core::ptr::NonNull;

use worldports::{LibraryCall, Stateless, World, WorldExt};

use devlib::decl::call::failed;
use devlib::decl::read::{Reader, UNREAD};
use devlib::library;
use devlib::{LoadError, Status, Version};

library! {
    /// NVIDIA's management library, `libnvidia-ml.so.1`, which comes with the driver.
    name: Nvml,
    sonames: ["libnvidia-ml.so.1"],
    version: {
        function: "nvmlSystemGetNVMLVersion",
        read: NvmlVersion,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: minimum,
    resolve: dlsym,
}

/// `NVML_SYSTEM_NVML_VERSION_BUFFER_SIZE`: the most the library writes, its NUL included.
const VERSION_SIZE: u8 = 80;

/// `nvmlReturn_t nvmlSystemGetNVMLVersion(char* version, unsigned int length)`: the CUDA major
/// version, then the driver's release (`13.580.196.07`).
#[derive(Debug)]
pub enum NvmlVersion {}

impl Reader for NvmlVersion {
    type Returned = c_int;
    const SHAPE: Version = Version::release("0");

    unsafe fn read<C, W>(w: &W, f: NonNull<c_void>) -> Result<Version, LoadError>
    where
        C: LibraryCall<Handle = (), Returned = c_int, Fails: Stateless>,
        W: World,
    {
        type Function = unsafe extern "C" fn(*mut c_char, c_uint) -> c_int;
        // SAFETY: the caller's contract: `f` is the looked-up definition of the name this reader
        // reads, of this signature, as `Loader`'s `# Safety` promises of every address it answers.
        let f = unsafe { core::mem::transmute::<NonNull<c_void>, Function>(f) };
        let mut text = [0_u8; VERSION_SIZE as usize];
        let out = text.as_mut_ptr().cast::<c_char>();
        let status = w.call::<C>(()).run(
            // SAFETY: `f` writes at most the length given through its argument, a live local.
            #[inline(always)]
            || unsafe { f(out, c_uint::from(VERSION_SIZE)) },
        );
        failed::<C>(&status)?;
        parse(&text).ok_or(UNREAD)
    }
}

/// The dotted number in `text`, up to its NUL.
fn parse(text: &[u8]) -> Option<Version> {
    let text = text.split(|&byte| byte == 0).next()?;
    let mut parts = [0_u32; 4];
    let mut count = 0;
    for part in text.split(|&byte| byte == b'.') {
        let part = str::from_utf8(part).ok()?.parse().ok()?;
        *parts.get_mut(count)? = part;
        count += 1;
    }
    Version::from_parts(&parts[..count])
}

/// Binds NVML in world `w` and returns what it was found as: its line of a status report.
///
/// The library's own calls while it opens are told to `w`. A program over several families
/// lists them in one report, `devlib::report::<(Nvml, ..)>(&w)`.
#[must_use]
pub fn status(w: &impl World) -> Status {
    devlib::status::<Nvml>(w)
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn the_version_is_the_dotted_number_before_the_nul() {
        let read = |text: &[u8]| parse(text).map(|version| version.to_string());
        assert_eq!(read(b"13.580.196.07\0\0").as_deref(), Some("13.580.196.7"));
        assert_eq!(read(b"12.535.54"), Some("12.535.54".to_owned()));
        for garbled in [&b""[..], b"\0", b"driver", b"13.580.", b"1.2.3.4.5"] {
            assert_eq!(read(garbled), None, "{garbled:?}");
        }
    }
}
