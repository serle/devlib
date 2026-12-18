//! Solarflare's `ef_vi`, `libciul.so.1`, for devlib: the library and its driver-interface
//! digest ([`Efvi`]), and its line of a status report ([`status`]).
//!
//! **Unproven:** no part of this crate has run against a real copy of `ef_vi`.
//!
//! The crate is a declaration only. It binds the library, reads its driver-interface digest and reports it,
//! comparing it with nothing: the char driver checks the interface itself, at the first
//! allocation. No function of `ef_vi` is catalogued, so a
//! consumer's table writes each signature itself, and no test here has compared one with the
//! headers. The declaration has run only against a table of Rust
//! functions that stands for the library.
//!
//! ```no_run
//! use core::ffi::c_int;
//!
//! use devlib::LoadError;
//! use worldports::World;
//!
//! #[devlib::table(library = devlib_efvi::Efvi)]
//! struct Driver {
//!     ef_driver_open: unsafe extern "C" fn(*mut c_int) -> c_int,
//!     ef_driver_close: unsafe extern "C" fn(c_int) -> c_int,
//! }
//!
//! /// The entries a program opens and closes the driver with.
//! fn driver<W: World>(w: &W) -> Result<&'static Driver, LoadError> {
//!     Driver::resolve(w)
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
//! x86-64 Linux only: the digest's function is called as that target's C ABI passes its answer. Building for another target is a compile error, until the
//! declaration is checked there.

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!(
    "devlib-efvi speaks ef_vi's ABI as x86-64 Linux lays it out: another target needs its own layouts checked first"
);

mod library;

pub use library::{Efvi, status};
