//! XRT's core utilities, `libxrt_coreutil.so.2`, for devlib: the library and its release
//! ([`Xrt`]), and its line of a status report ([`status`]).
//!
//! **Unproven:** no part of this crate has run against a real copy of XRT.
//!
//! The crate is a declaration only. It binds the library, unpacks its version code, holds it to devlib's one
//! floor and reports it; no function of XRT's C API is catalogued, so a
//! consumer's table writes each signature itself, and no test here has compared one with the
//! headers. The declaration has run only against a table of Rust
//! functions that stands for the library.
//!
//! ```no_run
//! use core::ffi::{c_int, c_uint, c_void};
//!
//! use devlib::LoadError;
//! use worldports::World;
//!
//! #[devlib::table(library = devlib_xrt::Xrt)]
//! struct Card {
//!     xrtDeviceOpen: unsafe extern "C" fn(c_uint) -> *mut c_void,
//!     xrtDeviceClose: unsafe extern "C" fn(*mut c_void) -> c_int,
//! }
//!
//! /// The entries a program opens and closes a card with.
//! fn card<W: World>(w: &W) -> Result<&'static Card, LoadError> {
//!     Card::resolve(w)
//! }
//! ```
//!
//! `resolve` never waits: while another thread of the same world binds the library or resolves
//! the same table, it answers [`LoadError::NotYet`](devlib::LoadError::NotYet), which says to
//! ask again and is no refusal. `resolve_by` waits, until a deadline on the world's clock.
//!
//! Every entry of such a table is an unsafe function pointer of the signature the consumer
//! wrote: a wrong argument list is undefined behaviour. No entry is called in a forked child.
//!
//! # Platform
//!
//! x86-64 Linux only: the version function is called as that target's C ABI passes its answer. Building for another target is a compile error, until the
//! declaration is checked there.

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!(
    "devlib-xrt speaks XRT's ABI as x86-64 Linux lays it out: another target needs its own layouts checked first"
);

mod library;

pub use library::{Xrt, status};
