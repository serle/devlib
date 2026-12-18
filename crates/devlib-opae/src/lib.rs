//! OPAE's C library, `libopae-c.so.2`, for devlib, report only: the library and its version
//! ([`Opae`]), and its line of a status report ([`status`]).
//!
//! **Unproven:** no part of this crate has run against a real copy of OPAE.
//!
//! The crate is a declaration only, and the declaration is report only: it binds the library,
//! reads its version and reports it, checks it against no floor, and resolves no table. A
//! table that names [`Opae`] does not compile. A program lists it in its report:
//!
//! ```no_run
//! use worldports_host::Host;
//!
//! println!("{}", devlib_opae::status(&Host));
//! // libopae-c.so.2    found 2.14.1 (opened)   report only
//! ```
//!
//! No call of OPAE is made but the version function, while the library binds; it is told to
//! the world like any library call. It is not made in a forked child.
//!
//! # Platform
//!
//! x86-64 Linux only: the version structure is laid out, and its function called, as that target's C ABI has
//! them. Building for another target is a compile error, until the
//! declaration is checked there.

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!(
    "devlib-opae speaks OPAE's ABI as x86-64 Linux lays it out: another target needs its own layouts checked first"
);

mod library;

pub use library::{Opae, status};
