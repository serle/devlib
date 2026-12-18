//! The library itself: its version function and its getter, both callable before `cuInit`.

use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr::NonNull;

use worldports::{LibraryCall, Stateless, World, WorldExt};

use devlib::decl::call::Ask;
use devlib::decl::read::out_int;
use devlib::library;
use devlib::{LoadError, Status, Version};

library! {
    /// The CUDA driver API, `libcuda.so.1`.
    name: Cuda,
    sonames: ["libcuda.so.1"],
    version: {
        function: "cuDriverGetVersion",
        read: out_int,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: minimum,
    resolve: {
        getter: "cuGetProcAddress_v2",
        ask: ProcAddress,
        takes_version: true,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
}

/// `CUresult cuGetProcAddress_v2(const char*, void**, int, cuuint64_t, CUdriverProcAddressQueryResult*)`.
type GetProcAddress =
    unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int, u64, *mut c_int) -> c_int;

/// `CU_GET_PROC_ADDRESS_DEFAULT`: the default and per-thread-default-stream forms as built.
const DEFAULT: u64 = 0;

/// How `cuGetProcAddress_v2` is asked: for the entry whose signature the driver API version
/// asked at defines (`cuMemPrefetchAsync` at 12020 is the `CUmemLocation` form).
#[derive(Debug)]
pub enum ProcAddress {}

impl Ask for ProcAddress {
    type Handle = ();
    type Returned = c_int;

    /// CUDA takes no device (`device` is null). Any status but success is an entry the driver
    /// does not have at that version.
    unsafe fn ask<C, W>(
        w: &W,
        getter: NonNull<c_void>,
        device: *mut c_void,
        name: &CStr,
        at: Version,
    ) -> Result<Option<NonNull<c_void>>, LoadError>
    where
        C: LibraryCall<Handle = (), Returned = c_int, Fails: Stateless>,
        W: World,
    {
        debug_assert!(device.is_null(), "CUDA's getter takes no device");
        let Some(at) = at.as_number().and_then(|n| c_int::try_from(n).ok()) else {
            return Ok(None);
        };
        // SAFETY: the caller's contract: `getter` is the looked-up definition of
        // `cuGetProcAddress_v2`, of this signature, as `Loader`'s `# Safety` promises of every
        // address it answers.
        let getter = unsafe { core::mem::transmute::<NonNull<c_void>, GetProcAddress>(getter) };
        let mut entry: *mut c_void = core::ptr::null_mut();
        let mut found: c_int = -1;
        let (out, query) = (&raw mut entry, &raw mut found);
        let status = w.call::<C>(()).run(
            // SAFETY: `name` is NUL-terminated; the driver writes one pointer and one status,
            // both live locals. `cuGetProcAddress` is callable before `cuInit`.
            #[inline(always)]
            || unsafe { getter(name.as_ptr(), out, at, DEFAULT, query) },
        );
        // CUDA_SUCCESS, and CU_GET_PROC_ADDRESS_SUCCESS: found at that version.
        Ok(NonNull::new(entry).filter(|_| status == 0 && found == 0))
    }
}

/// Binds the CUDA driver in world `w` and returns what it was found as: its line of a status
/// report.
///
/// The library's own calls while it opens are told to `w`. A program over several families
/// lists them in one report, `devlib::report::<(Cuda, ..)>(&w)`.
#[must_use]
pub fn status(w: &impl World) -> Status {
    devlib::status::<Cuda>(w)
}
