//! `devlib`: opens the device driver libraries of a Linux host at runtime.
//!
//! Each library (the CUDA driver, libibverbs, DPDK, `ef_vi` and the rest) is bound once per
//! process, from the copy the process already holds when there is one and by `dlopen`
//! otherwise; its version is checked against one floor, the highest of the requirement rows
//! its consumers compile in; symbol tables resolve through the library's own strategy; and a
//! status report tells the operator what was found.
//!
//! This crate is the core, and declares no library: each library family is a crate of its own,
//! `devlib-<family>` (`devlib-cuda`, `devlib-ibverbs`, `devlib-dpdk`, `devlib-bpf` and the rest),
//! which depends on this one. Here are the binding, the union of rows and its floor, the
//! declaration vocabulary and table resolution.
//!
//! A family is for a user-space library: one a vendor or a project ships, that a program
//! loads, and that reaches its device its own way. What the Linux kernel itself exposes (a
//! system call, an ioctl, a netlink family, an `io_uring` operation) and the C runtime every
//! process has are the world's, `worldports`', and no family's. A protocol is a family where the
//! process at its other end owns a device and takes or gives device memory over it, as a Wayland
//! compositor does (`devlib-wayland`): it opens no library, so nothing of this crate's binding
//! applies to it.
//!
//! # Platform
//!
//! A Linux host, kernel 7.0 and later, only. Building for any other target, or for a static musl
//! target, is a compile error.

#[cfg(not(target_os = "linux"))]
compile_error!("devlib supports a Linux host only (kernel 7.0 and later)");
#[cfg(all(target_env = "musl", target_feature = "crt-static"))]
compile_error!(
    "devlib needs the dynamic loader: a static musl binary cannot dlopen, and its dlsym(RTLD_DEFAULT) finds nothing"
);

// The macros name the core as `::devlib`, here as in a family's crate.
extern crate self as devlib;

pub mod abi;
mod as_code;
mod binding;
mod callbacks;
mod catalogue;
mod counted;
mod creator;
mod data;
pub mod decl;
mod dl;
pub mod errno;
mod error;
pub mod fails;
#[cfg(feature = "firmware")]
mod firmware;
#[cfg(feature = "fixtures")]
mod fixtures;
mod handle;
pub mod handover;
pub mod lease;
#[cfg(all(test, feature = "firmware"))]
mod mem_fs;
mod report;
mod rows;
mod table;
#[cfg(feature = "test_util")]
pub mod test_util;
mod version;
pub mod word;

pub use as_code::AsCode;
pub use binding::{Binding, Library, Origin};
pub use catalogue::{Binds, Catalogued, Columns, MayBind, One};
pub use counted::{Counted, EndRefusal, Undo, Undone};
pub use creator::Creator;
pub use data::{Global, GlobalEntry, PerThread, ThreadLocal};
pub use devlib_macros::{abi, catalogue, library, table};
pub use error::LoadError;
#[cfg(feature = "firmware")]
pub use firmware::Device;
pub use handle::HandleTable;
pub use report::{Libraries, Status, report, status};
pub use rows::Requirement;
pub use version::Version;

/// What the `#[devlib::table]` expansion reaches. Not surface.
#[doc(hidden)]
pub mod __private;
