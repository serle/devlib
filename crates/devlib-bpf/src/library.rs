//! The library itself: its release, read through two functions together.
//!
//! The soname's ABI pins 1.0 for a shared copy, but a static copy carries no soname, so the
//! release is read: `libbpf_major_version` and `libbpf_minor_version`, new in 0.6.0. devlib's
//! own row is the ABI's 1.0, which refuses a static 0.x copy (its error convention differs)
//! and, through the absent functions, one older than 0.6.0.

use devlib::decl::read::major_minor;
use devlib::{Status, library};
use worldports::World;

library! {
    /// libbpf, `libbpf.so.1`.
    name: Bpf,
    sonames: ["libbpf.so.1"],
    version: {
        functions: ["libbpf_major_version", "libbpf_minor_version"],
        read: major_minor,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: minimum,
    resolve: dlvsym,
    // `LIBBPF_1.2.0` came in release 1.2: a release floor covers a node.
    nodes: named_by_release,
    // ABI 1, the soname's
    requires: [{ capability: "bpf:abi", required: { release: "1.0" } }],
}

/// Binds libbpf in world `w` and returns what it was found as: its line of a status
/// report.
///
/// The library's own calls while it opens are told to `w`. A program over several families
/// lists them in one report, `devlib::report::<(Bpf, ..)>(&w)`.
#[must_use]
pub fn status(w: &impl World) -> Status {
    devlib::status::<Bpf>(w)
}
