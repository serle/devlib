//! A consumer of libfxtick that needs 1.1.0: its table, through the real attribute.

use core::ffi::c_int;

use devlib::{LoadError, Version};

/// This crate's table and its row.
#[devlib::table(library = devlib::__private::fixtures::FxUnion, requires("tick:count" = Version::number(10100)))]
pub struct Tick {
    fxtick: unsafe extern "C" fn() -> c_int,
}

/// Resolves this crate's table in `w`: the number of entries it holds.
///
/// # Errors
///
/// The binding's refusal.
pub fn resolve(w: &impl worldports::World) -> Result<usize, LoadError> {
    Tick::resolve(w).map(|_| 1)
}
