//! The library itself: its driver-interface digest, reported and not compared.
//!
//! `ef_vi_driver_interface_str()` is an md5 of the char driver's headers (onload 6.2.0
//! `src/lib/ciul/mmake.mk:113-120`). No loaded driver exports that hash: the char driver checks
//! the interface itself and refuses an unknown one with `ELIBACC` at the first allocation
//! (`src/driver/linux_char/efch_manager.c:123-151`).

use core::ffi::{CStr, c_char, c_void};
use core::ptr::NonNull;

use worldports::{LibraryCall, Stateless, World, WorldExt};

use devlib::decl::read::{Reader, UNREAD};
use devlib::library;
use devlib::{LoadError, Status, Version};

library! {
    /// Solarflare's `ef_vi`, `libciul.so.1`.
    name: Efvi,
    sonames: ["libciul.so.1"],
    version: {
        function: "ef_vi_driver_interface_str",
        read: Digest,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: report,
    resolve: dlsym,
}

/// An md5 written as 32 hex digits, surrounding blanks aside.
fn parse_digest(text: &[u8]) -> Option<Version> {
    let text = text.trim_ascii();
    if text.len() != 32 {
        return None;
    }
    let (pairs, _) = text.as_chunks::<2>();
    let mut bytes = [0u8; 16];
    for (byte, pair) in bytes.iter_mut().zip(pairs) {
        *byte = u8::from_str_radix(core::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(Version::digest(bytes))
}

/// `const char* ef_vi_driver_interface_str(void)`, 32 hex digits, read as a digest by value.
#[derive(Debug)]
pub enum Digest {}

impl Reader for Digest {
    type Returned = *const c_char;
    const SHAPE: Version = Version::digest([0; 16]);

    unsafe fn read<C, W>(w: &W, f: NonNull<c_void>) -> Result<Version, LoadError>
    where
        C: LibraryCall<Handle = (), Returned = *const c_char, Fails: Stateless>,
        W: World,
    {
        // SAFETY: the caller's contract: `f` is the looked-up definition of the name this reader
        // reads, of this signature, as `Loader`'s `# Safety` promises of every address it answers.
        let f = unsafe {
            core::mem::transmute::<NonNull<c_void>, unsafe extern "C" fn() -> *const c_char>(f)
        };
        let text = w.call::<C>(()).run(
            // SAFETY: it takes no argument.
            #[inline(always)]
            || unsafe { f() },
        );
        if text.is_null() {
            return Err(UNREAD);
        }
        // SAFETY: non-null, and a NUL-terminated string in the library's own data.
        let text = unsafe { CStr::from_ptr(text) };
        parse_digest(text.to_bytes()).ok_or(UNREAD)
    }
}

/// Binds `ef_vi` in world `w` and returns what it was found as: its line of a status
/// report.
///
/// The library's own calls while it opens are told to `w`. A program over several families
/// lists them in one report, `devlib::report::<(Efvi, ..)>(&w)`.
#[must_use]
pub fn status(w: &impl World) -> Status {
    devlib::status::<Efvi>(w)
}

#[cfg(test)]
mod tests {
    use super::parse_digest;

    #[test]
    fn the_digest_is_32_hex_digits() {
        let found = parse_digest(b"0123456789abcdef0123456789ABCDEF\n").expect("it parses");
        assert_eq!(found.to_string(), "0123456789abcdef0123456789abcdef");
        assert_eq!(parse_digest(b"0123"), None);
    }
}
