//! The calls devlib makes itself while a library opens: its version function and its getter,
//! each an entry `library!` declares and made as a world call.

use core::ffi::{CStr, c_void};
use core::ptr::NonNull;

use worldports::{Handle, LibraryCall, LibraryCallExt, Stateless, World};

use crate::{LoadError, Version};

/// Refuses `answer` when entry `C`'s convention reads a failure in it, naming the entry and the
/// code; the binding fills in `library`.
///
/// # Errors
///
/// `CallFailed`, with the code's name where the entry lists it.
pub fn failed<C>(answer: &C::Returned) -> Result<(), LoadError>
where
    C: LibraryCall<Fails: Stateless>,
{
    match C::failure(answer) {
        None => Ok(()),
        Some(code) => Err(LoadError::CallFailed {
            library: "",
            entry: C::ENTRY,
            code,
            name: C::CODES.iter().find(|c| c.1 == code).map(|c| c.0),
        }),
    }
}

/// How one library's getter is asked for an entry: the type a `resolve` row's `ask` names.
pub trait Ask {
    /// What the getter is asked on: `()`, or the device of a per-device getter.
    type Handle: Handle;
    /// What the getter returns in C.
    type Returned;

    /// Asks the getter at `getter` for `name` at version `at`, as entry `C` told to world `w`,
    /// and returns the entry's address: `None` when the library has no such entry at that
    /// version. `device` is
    /// the device of a per-device table, null otherwise; a getter that takes no version ignores
    /// `at`.
    ///
    /// # Errors
    ///
    /// `CallFailed` when the getter's own answer is a failure, or a world refused the call.
    ///
    /// # Safety
    ///
    /// `getter` is the looked-up definition of the function this type asks, of its signature,
    /// and `device` is null or a live device that function accepts.
    unsafe fn ask<C, W>(
        w: &W,
        getter: NonNull<c_void>,
        device: *mut c_void,
        name: &CStr,
        at: Version,
    ) -> Result<Option<NonNull<c_void>>, LoadError>
    where
        C: LibraryCall<Handle = Self::Handle, Returned = Self::Returned, Fails: Stateless>,
        W: World;
}
