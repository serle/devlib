//! A consumer of libfxtick that needs 1.3.0, above the fixture's 1.2.0: its table, through the
//! real attribute, and a function that touches neither.

use core::ffi::c_int;

use devlib::{LoadError, Version};

/// This crate's table and its row.
#[devlib::table(library = devlib::__private::fixtures::FxUnion, requires("tick:twice" = Version::number(10300)))]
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

/// Something else this crate offers, which never touches its table.
#[must_use]
#[inline(never)]
pub fn other() -> u32 {
    7
}
