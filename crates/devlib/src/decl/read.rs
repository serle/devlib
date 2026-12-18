//! The version readers several libraries share; a reader for one library's own signature
//! lives in that library's module.

use core::ffi::{CStr, c_char, c_int, c_uint, c_void};
use core::ptr::NonNull;

use worldports::{LibraryCall, Stateless, World, WorldExt};

use super::call::failed;
use crate::{LoadError, Version};

/// What a reader returns when the function read nothing usable: the object answers to the
/// library's name but its version function does not give the library's version. The
/// binding fills in `library`.
pub const UNREAD: LoadError = LoadError::Mismatch {
    library: "",
    found: Version::unknown(),
    expected: Version::unknown(),
    symbol: None,
};

/// How one version function is called and its answer read: the type a `version` row's `read`
/// names.
pub trait Reader {
    /// What the version function returns in C.
    type Returned;
    /// The shape of the version it reads.
    const SHAPE: Version;

    /// Calls the version function at `f`, as entry `C` told to world `w`, and reads the version
    /// it gives.
    ///
    /// # Errors
    ///
    /// `CallFailed` when the function's answer is a failure by the entry's convention, or a
    /// world refused the call; [`UNREAD`] when it answered nothing this reader can read.
    ///
    /// # Safety
    ///
    /// `f` is the looked-up definition of the function this reader reads, of its signature.
    unsafe fn read<C, W>(w: &W, f: NonNull<c_void>) -> Result<Version, LoadError>
    where
        C: LibraryCall<Handle = (), Returned = Self::Returned, Fails: Stateless>,
        W: World;
}

/// How two version functions are called together and their answers read as one version.
pub trait PairReader {
    /// What each of the two functions returns in C.
    type Returned;
    /// The shape of the version it reads.
    const SHAPE: Version;

    /// Calls the functions at `first` and `second`, as entries `C0` and `C1` told to world `w`,
    /// and reads the version they give.
    ///
    /// # Errors
    ///
    /// As [`Reader::read`].
    ///
    /// # Safety
    ///
    /// `first` and `second` are the looked-up definitions of the two functions this reader
    /// reads, in its order, each of its signature.
    unsafe fn read<C0, C1, W>(
        w: &W,
        first: NonNull<c_void>,
        second: NonNull<c_void>,
    ) -> Result<Version, LoadError>
    where
        C0: LibraryCall<Handle = (), Returned = Self::Returned, Fails: Stateless>,
        C1: LibraryCall<Handle = (), Returned = Self::Returned, Fails: Stateless>,
        W: World;
}

/// `int f(int*)`, `0` for success: CUDA's `cuDriverGetVersion`.
#[derive(Debug)]
pub enum out_int {}

impl Reader for out_int {
    type Returned = c_int;
    const SHAPE: Version = Version::number(0);

    unsafe fn read<C, W>(w: &W, f: NonNull<c_void>) -> Result<Version, LoadError>
    where
        C: LibraryCall<Handle = (), Returned = c_int, Fails: Stateless>,
        W: World,
    {
        // SAFETY: the caller's contract: `f` is the looked-up definition of the name this reader
        // reads, of this signature, as `Loader`'s `# Safety` promises of every address it answers.
        let f = unsafe {
            core::mem::transmute::<NonNull<c_void>, unsafe extern "C" fn(*mut c_int) -> c_int>(f)
        };
        let mut v: c_int = -1;
        let out = &raw mut v;
        let status = w.call::<C>(()).run(
            // SAFETY: `f` writes one `int` through its argument, a live local.
            #[inline(always)]
            || unsafe { f(out) },
        );
        failed::<C>(&status)?;
        match u32::try_from(v) {
            Ok(v) if status == 0 => Ok(Version::number(v)),
            _ => Err(UNREAD),
        }
    }
}

/// `const char* f(void)`, a dotted release, after any leading text (`"DPDK 25.11.3"`).
#[derive(Debug)]
pub enum dotted {}

impl Reader for dotted {
    type Returned = *const c_char;
    const SHAPE: Version = Version::release("0");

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
            // SAFETY: the function takes no argument.
            #[inline(always)]
            || unsafe { f() },
        );
        failed::<C>(&text)?;
        if text.is_null() {
            return Err(UNREAD);
        }
        // SAFETY: non-null, and a NUL-terminated string that lives as long as the library, by
        // the caller's contract.
        let text = unsafe { CStr::from_ptr(text) };
        dotted_release(text.to_bytes()).ok_or(UNREAD)
    }
}

/// `void f(int*, int*, int*)`, major, minor and patch: NVSHMEM.
#[derive(Debug)]
pub enum out_triple {}

impl Reader for out_triple {
    type Returned = ();
    const SHAPE: Version = Version::release("0");

    unsafe fn read<C, W>(w: &W, f: NonNull<c_void>) -> Result<Version, LoadError>
    where
        C: LibraryCall<Handle = (), Returned = (), Fails: Stateless>,
        W: World,
    {
        // SAFETY: the caller's contract: `f` is the looked-up definition of the name this reader
        // reads, of this signature, as `Loader`'s `# Safety` promises of every address it answers.
        let f = unsafe {
            core::mem::transmute::<
                NonNull<c_void>,
                unsafe extern "C" fn(*mut c_int, *mut c_int, *mut c_int),
            >(f)
        };
        let (mut major, mut minor, mut patch): (c_int, c_int, c_int) = (-1, -1, -1);
        let (a, b, c) = (&raw mut major, &raw mut minor, &raw mut patch);
        w.call::<C>(()).run(
            // SAFETY: `f` writes one `int` through each argument, each a live local.
            #[inline(always)]
            || unsafe { f(a, b, c) },
        );
        let parts = [major, minor, patch].map(|p| u32::try_from(p).ok());
        match parts {
            [Some(a), Some(b), Some(c)] => Version::from_parts(&[a, b, c]).ok_or(UNREAD),
            _ => Err(UNREAD),
        }
    }
}

/// `unsigned f(void)` and `unsigned g(void)`, major and minor, read together: libbpf's
/// `libbpf_major_version` and `libbpf_minor_version`.
#[derive(Debug)]
pub enum major_minor {}

impl PairReader for major_minor {
    type Returned = c_uint;
    const SHAPE: Version = Version::release("0");

    unsafe fn read<C0, C1, W>(
        w: &W,
        first: NonNull<c_void>,
        second: NonNull<c_void>,
    ) -> Result<Version, LoadError>
    where
        C0: LibraryCall<Handle = (), Returned = c_uint, Fails: Stateless>,
        C1: LibraryCall<Handle = (), Returned = c_uint, Fails: Stateless>,
        W: World,
    {
        type Part = unsafe extern "C" fn() -> c_uint;
        // SAFETY: the caller's contract: `first` is the looked-up definition of its name, of this
        // signature (`Loader`'s `# Safety`).
        let major = unsafe { core::mem::transmute::<NonNull<c_void>, Part>(first) };
        // SAFETY: the caller's contract: `second` is the looked-up definition of its name, of
        // this signature (`Loader`'s `# Safety`).
        let minor = unsafe { core::mem::transmute::<NonNull<c_void>, Part>(second) };
        let major = w.call::<C0>(()).run(
            // SAFETY: it takes no argument.
            #[inline(always)]
            || unsafe { major() },
        );
        failed::<C0>(&major)?;
        let minor = w.call::<C1>(()).run(
            // SAFETY: it takes no argument.
            #[inline(always)]
            || unsafe { minor() },
        );
        failed::<C1>(&minor)?;
        Version::from_parts(&[major, minor]).ok_or(UNREAD)
    }
}

/// One dotted part of the real file name of the object holding `at`, counted after its
/// `.so.`, as a release: part 2 of `libibverbs.so.1.15.61.0` is `61`. The loader records
/// the path the object was opened by, often the soname's link and possibly relative to the
/// working directory of that moment, so the name is the kernel's, of the file it maps the
/// object from: absolute, its links resolved. An object that is the executable (a static
/// copy) has no such name, and reads as the unread version, which only rows of the release shape
/// fail, as `DriverTooOld`; a library resolved by node (libibverbs) never reaches here from a
/// static copy, which the binding refuses first as `Mismatch` naming its witness. A shared
/// object whose name does not parse is `Mismatch`, with no symbol.
pub(crate) fn file_name_part(
    l: &impl worldports::Loader,
    at: NonNull<c_void>,
    part: usize,
) -> Result<Version, LoadError> {
    if crate::dl::in_executable(l, at) {
        return Ok(Version::unknown());
    }
    let parsed = || {
        let path = crate::dl::mapped_file_at(l, at)?;
        let name = path.file_name()?.to_str()?;
        let (_, parts) = name.rsplit_once(".so.")?;
        Version::parse_release(parts.split('.').nth(part)?)
    };
    parsed().ok_or(UNREAD)
}

/// The first run of digits and dots in `text`, as a release: `"DPDK 25.11.3"` is `25.11.3`,
/// `"3.6.0098-rc"` is `3.6.0098`.
pub(crate) fn dotted_release(text: &[u8]) -> Option<Version> {
    let start = text.iter().position(u8::is_ascii_digit)?;
    let run = &text[start..];
    let end = run
        .iter()
        .position(|c| !(c.is_ascii_digit() || *c == b'.'))
        .unwrap_or(run.len());
    let run = run[..end].strip_suffix(b".").unwrap_or(&run[..end]);
    Version::parse_release(core::str::from_utf8(run).ok()?)
}

#[cfg(test)]
mod tests {
    use core::ptr::NonNull;

    use super::{dotted_release, file_name_part};
    use crate::Version;

    #[cfg_attr(
        miri,
        ignore = "calls the dynamic loader (dlsym, dladdr1), which Miri cannot run"
    )]
    #[test]
    fn a_release_is_read_from_the_real_file_name() {
        // libc.so.6 is a link to nothing with parts past its ABI on glibc 2.34 and later.
        let l = worldports_host::DlLoader;
        let f = crate::dl::sym(&l, crate::dl::Scope::Process, c"gnu_get_libc_version")
            .expect("glibc exports it");
        assert_eq!(file_name_part(&l, f, 0), Ok(Version::release("6")));
        assert_eq!(file_name_part(&l, f, 1), Err(super::UNREAD));
        let nowhere = NonNull::dangling();
        assert_eq!(file_name_part(&l, nowhere, 0), Err(super::UNREAD));
        let here = a_release_is_read_from_the_real_file_name as fn() as *mut core::ffi::c_void;
        let here = NonNull::new(here).expect("a function's address");
        assert_eq!(
            file_name_part(&l, here, 2),
            Ok(Version::unknown()),
            "the executable has no file-name release: unread, not refused"
        );
    }

    #[test]
    fn a_dotted_release_is_found_after_its_leading_text() {
        assert_eq!(
            dotted_release(b"DPDK 25.11.3"),
            Some(Version::release("25.11.3"))
        );
        assert_eq!(
            dotted_release(b"3.6.0098-rc1")
                .map(|v| v.to_string())
                .as_deref(),
            Some("3.6.0098")
        );
        assert_eq!(dotted_release(b"2.16."), Some(Version::release("2.16")));
        assert_eq!(dotted_release(b"no version"), None);
        assert_eq!(dotted_release(b"1.2.3.4.5"), None);
    }
}
