//! The library itself: its release, which one function writes as three numbers.

use devlib::decl::read::out_triple;
use devlib::{Status, library};
use worldports::World;

library! {
    /// NVSHMEM's host library, `libnvshmem_host.so`.
    name: Nvshmem,
    sonames: ["libnvshmem_host.so"],
    version: {
        function: "nvshmemx_vendor_get_version_info",
        read: out_triple,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: minimum,
    resolve: dlsym,
    // the version function is new in 2.11.0
    requires: [{ capability: "nvshmem:version", required: { release: "2.11.0" } }],
}

/// Binds NVSHMEM in world `w` and returns what it was found as: its line of a status
/// report.
///
/// The library's own calls while it opens are told to `w`. A program over several families
/// lists them in one report, `devlib::report::<(Nvshmem, ..)>(&w)`.
#[must_use]
pub fn status(w: &impl World) -> Status {
    devlib::status::<Nvshmem>(w)
}
