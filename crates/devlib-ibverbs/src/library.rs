//! The library itself: no version function; its nodes are probed by witness, and rdma-core's
//! release is read from the library's file name.

use devlib::{Status, library};
use worldports::World;

library! {
    /// The verbs library, `libibverbs.so.1`.
    name: Ibverbs,
    sonames: ["libibverbs.so.1"],
    version: {
        // the nodes a row may name, oldest first, each with a symbol defined at it
        nodes: [
            { node: "IBVERBS_1.1", witness: "ibv_reg_mr" },
            { node: "IBVERBS_1.5", witness: "ibv_get_pkey_index" },
            { node: "IBVERBS_1.8", witness: "ibv_reg_mr_iova2" },
            { node: "IBVERBS_1.10", witness: "ibv_import_pd" },
            { node: "IBVERBS_1.11", witness: "_ibv_query_gid_ex" },
            { node: "IBVERBS_1.12", witness: "ibv_reg_dmabuf_mr" },
            { node: "IBVERBS_1.13", witness: "ibv_is_fork_initialized" },
        ],
        // rdma-core's release, from the bound object's real file name,
        // `libibverbs.so.1.<abi>.<release>.0`: what NVIDIA's "libibverbs ≥ 1.14.44"
        // means. The release is the third part.
        release: { file_name_part: 2 },
    },
    compare: minimum,
    resolve: dlvsym,
}

/// Binds libibverbs in world `w` and returns what it was found as: its line of a status
/// report.
///
/// The library's own calls while it opens are told to `w`. A program over several families
/// lists them in one report, `devlib::report::<(Ibverbs, ..)>(&w)`.
#[must_use]
pub fn status(w: &impl World) -> Status {
    devlib::status::<Ibverbs>(w)
}
