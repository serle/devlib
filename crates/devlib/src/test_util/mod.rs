//! What a family's tests share, behind the feature `test_util`.
//!
//! - [`Headers`]: the checks of a family's C types and signatures against the installed
//!   headers.
//! - [`Watch`] and [`Seen`]: the observer that counts and refuses a family's calls.
//! - [`assert_builds_alone`]: that a family brings no other family and turns on no feature of
//!   the core; [`assert_builds_beside`], the same with named sibling families allowed.
//! - [`assert_public_api`]: a crate's public surface against its committed snapshot.
//! - [`Doors`]: the source lane, a family's list of where its library calls back against its
//!   catalogue and the library's source.
//! - [`TableLoader`]: a loader over tables of Rust functions, a world for a library the machine
//!   does not have.
//! - [`alone`]: a test that forks, re-run in a process of its own, with [`threads`] to say how
//!   many threads that process has.
//! - [`watched_by`], [`watching`] and [`Pictures`]: memory one process writes while a second one,
//!   given a descriptor, reads it.
//! - [`absent`]: how a test says what it skipped, and how a run on a machine that has
//!   everything refuses a skip.
//!
//! Nothing here is for a program: the checks run the host's C compiler, beside the world.

mod alone;
mod doors;
mod graph;
mod headers;
mod skip;
mod surface;
mod table_loader;
mod watch;
mod watched;

pub use alone::{alone, threads};
pub use doors::Doors;
pub use graph::{assert_builds_alone, assert_builds_beside};
pub use headers::{Headers, Skipped, pkg_config};
pub use skip::absent;
pub use surface::assert_public_api;
pub use table_loader::TableLoader;
pub use watch::{Seen, Watch};
pub use watched::{Pictures, watched_by, watching};
