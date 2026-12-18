//! The library itself: one release line, four packages bound as one library.
//!
//! Each package is its own soname and its own object, found in the process by a witness of its
//! own. The line is checked in every package that carries a version function:
//! `libdoca_common`'s `doca_version_runtime` is the one known. Whether `libdoca_gpunetio`,
//! `libdoca_eth` and `libdoca_flow` each export one is owed to a machine with DOCA; until one
//! says so, the check reads `libdoca_common` alone, and a package confirmed to have a version
//! function gains `version: "…"` beside its witness.

use devlib::decl::read::dotted;
use devlib::{Status, library};
use worldports::World;

library! {
    /// DOCA, `libdoca_common.so`, `libdoca_gpunetio.so`, `libdoca_eth.so` and `libdoca_flow.so`.
    name: Doca,
    // all four bound at open, all or none
    sonames: [
        "libdoca_common.so",
        { soname: "libdoca_gpunetio.so", witness: "doca_gpu_create" },
        { soname: "libdoca_eth.so", witness: "doca_eth_rxq_create" },
        { soname: "libdoca_flow.so", witness: "doca_flow_init" },
    ],
    // "X.Y.NNNN": the third field is a build number, so the line compares (X, Y) only
    version: {
        function: "doca_version_runtime",
        read: dotted,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: { line: { major: 3, minor: 6 } },
    resolve: dlsym,
}

/// Binds DOCA in world `w` and returns what it was found as: its line of a status
/// report.
///
/// The library's own calls while it opens are told to `w`. A program over several families
/// lists them in one report, `devlib::report::<(Doca, ..)>(&w)`.
#[must_use]
pub fn status(w: &impl World) -> Status {
    devlib::status::<Doca>(w)
}
