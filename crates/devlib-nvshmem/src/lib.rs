//! NVSHMEM's host library, `libnvshmem_host.so`, for devlib: the library and its release
//! ([`Nvshmem`]), and its line of a status report ([`status`]).
//!
//! **Unproven:** no part of this crate has run against a real copy of NVSHMEM.
//!
//! The crate is a declaration only. It binds the library, reads its release, holds it to devlib's one floor and
//! reports it; no function of NVSHMEM is catalogued, so a
//! consumer's table writes each signature itself, and no test here has compared one with the
//! headers. The declaration has run only against a table of Rust
//! functions that stands for the library.
//!
//! ```no_run
//! use core::ffi::c_int;
//!
//! use devlib::{LoadError, Version};
//! use worldports::World;
//!
//! #[devlib::table(library = devlib_nvshmem::Nvshmem, requires("grid:pe" = Version::release("3.0")))]
//! struct Pe {
//!     nvshmem_my_pe: unsafe extern "C" fn() -> c_int,
//!     nvshmem_n_pes: unsafe extern "C" fn() -> c_int,
//! }
//!
//! /// The entries a program asks its place among the processing elements with.
//! fn pe<W: World>(w: &W) -> Result<&'static Pe, LoadError> {
//!     Pe::resolve(w)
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
//! x86-64 Linux only: the version function is called as that target's C ABI passes its arguments. Building for another target is a compile error, until the
//! declaration is checked there.

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!(
    "devlib-nvshmem speaks NVSHMEM's ABI as x86-64 Linux lays it out: another target needs its own layouts checked first"
);

mod library;

pub use library::{Nvshmem, status};
