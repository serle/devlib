//! DOCA, NVIDIA's data-path libraries for its DPUs and NICs, for devlib: the four packages
//! bound as one library on one release line ([`Doca`]), and its line of a status report
//! ([`status`]).
//!
//! **Unproven:** no part of this crate has run against a real copy of DOCA.
//!
//! The crate is a declaration only. It binds the four packages, all or none, reads the release of the common
//! package, holds it to DOCA's line and reports it; no function of DOCA is catalogued, so a
//! consumer's table writes each signature itself, and no test here has compared one with the
//! headers. The declaration has run only against a table of Rust
//! functions that stands for the library.
//!
//! ```no_run
//! use core::ffi::c_void;
//!
//! use devlib::LoadError;
//! use worldports::World;
//!
//! #[devlib::table(library = devlib_doca::Doca)]
//! struct Flow {
//!     doca_flow_port_stop: unsafe extern "C" fn(*mut c_void) -> i32,
//!     doca_flow_destroy: unsafe extern "C" fn(),
//! }
//!
//! /// The entries a program stops its flow ports with.
//! fn flow<W: World>(w: &W) -> Result<&'static Flow, LoadError> {
//!     Flow::resolve(w)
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
    "devlib-doca speaks DOCA's ABI as x86-64 Linux lays it out: another target needs its own layouts checked first"
);

mod library;

pub use library::{Doca, status};
