//! The library itself: no version function; its nodes are probed by witness, and rdma-core's
//! release is read from the library's file name.

use devlib::{Status, library};
use worldports::World;

library! {
    /// rdma-core's mlx5 provider, `libmlx5.so.1`: the same file libibverbs loads for a ConnectX.
    name: Mlx5dv,
    sonames: ["libmlx5.so.1"],
    version: {
        // the nodes a row may name, oldest first, each with a symbol defined at it
        nodes: [
            { node: "MLX5_1.0", witness: "mlx5dv_query_device" },
            { node: "MLX5_1.2", witness: "mlx5dv_init_obj" },
            { node: "MLX5_1.8", witness: "mlx5dv_is_supported" },
            { node: "MLX5_1.25", witness: "mlx5dv_reg_dmabuf_mr" },
        ],
        // rdma-core's release, from the bound object's real file name,
        // `libmlx5.so.1.<abi>.<release>.0`.
        release: { file_name_part: 2 },
    },
    compare: minimum,
    resolve: dlvsym,
}

/// Binds libmlx5 in world `w` and returns what it was found as: its line of a status report.
///
/// The library's own calls while it opens are told to `w`. A program over several families
/// lists them in one report, `devlib::report::<(Mlx5dv, ..)>(&w)`.
#[must_use]
pub fn status(w: &impl World) -> Status {
    devlib::status::<Mlx5dv>(w)
}
