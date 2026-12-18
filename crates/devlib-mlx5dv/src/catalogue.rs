//! mlx5dv's entries: the two functions of the library a queue is taken over with, and the two
//! calls this crate makes to the card itself, which run no code of the library's.

use core::ffi::c_int;

use devlib_ibverbs::abi::{ibv_cq, ibv_device, ibv_qp};

use crate::abi;
use crate::cq_ring::{Arm, CqRing, arm as arm_body};
use crate::library::Mlx5dv;
use crate::sq_ring::{SqRing, post as post_body};
use crate::wqe::Wqe;

devlib::catalogue! {
    unsafe library: Mlx5dv,
    file: "libmlx5.so.1",
    codes: crate::codes,
    functions: {
        /// Whether the device is one this library drives. It cannot fail.
        ///
        /// # Safety
        ///
        /// `device` is of libibverbs' list, or an open context's.
        mlx5dv_is_supported: {
            node: "MLX5_1.8",
            signature: unsafe extern "C" fn(device: *mut ibv_device) -> bool,
            fails: never, on: device, moves_ownership: false,
        },

        /// Stores where the queues and registers of the objects in `obj` are, each through its
        /// `out`. 0, or the `errno` value: `EOPNOTSUPP` for an object of another provider's.
        ///
        /// On a completion queue it also hands the queue over: the library no longer removes a
        /// destroyed pair's completions from it.
        ///
        /// # Safety
        ///
        /// `obj` is valid for reads, and for each kind `obj_type` names, its `in` is live and
        /// its `out` valid for a write.
        mlx5dv_init_obj: {
            node: "MLX5_1.2",
            signature: unsafe extern "C" fn(obj: *mut abi::mlx5dv_obj, obj_type: u64) -> c_int,
            fails: { code: returned }, environmental: [EOPNOTSUPP], misuse: [EINVAL],
            on: none, moves_ownership: true, refused_writes: nothing,
        },
    },
    calls: {
        /// Writes a request into the pair's send queue and rings it. 0, or `ENOMEM` where the
        /// queue has no room for it, and then nothing was written.
        ///
        /// # Safety
        ///
        /// `queue` is `qp`'s own, and `Sq::post`'s contract holds for `wqe`, whose inline data
        /// the pair has room for.
        post: {
            signature: unsafe fn(qp: *mut ibv_qp, queue: &mut SqRing, wqe: &Wqe<'_>) -> c_int,
            fails: { code: returned }, environmental: [ENOMEM], on: qp, moves_ownership: true,
            uses: {}, body: post_body, runs_library: false,
        },

        /// Asks for one event on the completion queue's channel. It cannot fail.
        ///
        /// # Safety
        ///
        /// `queue` is `cq`'s own.
        arm: {
            signature: unsafe fn(cq: *mut ibv_cq, queue: &mut CqRing, which: Arm),
            fails: never, on: cq, moves_ownership: false,
            uses: {}, body: arm_body, runs_library: false,
        },
    },
}
