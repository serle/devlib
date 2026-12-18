// SPDX-License-Identifier: Linux-OpenIB
// Transcribed from rdma-core's `infiniband/mlx5dv.h`:
// Copyright (c) 2017 Mellanox Technologies, Inc.  All rights reserved.

//! What `mlx5dv_init_obj` is asked and what it answers: where a queue pair's and a completion
//! queue's memory and registers are.

use core::ffi::{c_long, c_void};

use devlib_ibverbs::abi::{ibv_cq, ibv_qp};

devlib::abi! {
    /// One of a queue pair's two queues in memory.
    #[abi(c = "__typeof__(((struct mlx5dv_qp *)0)->sq)")]
    #[repr(C)]
    pub struct mlx5dv_qp_sq {
        /// Its first byte.
        pub buf: *mut c_void,
        /// How many blocks of 64 bytes it holds.
        pub wqe_cnt: u32,
        /// How many bytes one entry takes.
        pub stride: u32,
    }

    /// The register a queue pair is rung with.
    #[abi(c = "__typeof__(((struct mlx5dv_qp *)0)->bf)")]
    #[repr(C)]
    pub struct mlx5dv_qp_bf {
        /// Its first half.
        pub reg: *mut c_void,
        /// How many bytes a half is: the two halves are rung in turn. 0 for a register that is
        /// not doubled.
        pub size: u32,
    }

    /// Where a queue pair's queues and registers are.
    #[abi(c = "struct mlx5dv_qp")]
    #[repr(C)]
    pub struct mlx5dv_qp {
        /// Its doorbell record, two words: [`MLX5_RCV_DBR`](super::MLX5_RCV_DBR) and
        /// [`MLX5_SND_DBR`](super::MLX5_SND_DBR).
        pub dbrec: *mut u32,
        /// The send queue.
        pub sq: mlx5dv_qp_sq,
        /// The receive queue.
        pub rq: mlx5dv_qp_sq,
        /// The register.
        pub bf: mlx5dv_qp_bf,
        /// What of the fields below is asked for, and then answered.
        pub comp_mask: u64,
        /// Where the register's page is in the device's file.
        pub uar_mmap_offset: c_long,
        /// The number of its receive transport object.
        pub tirn: u32,
        /// The number of its send transport object.
        pub tisn: u32,
        /// The receive queue's number.
        pub rqn: u32,
        /// The send queue's number.
        pub sqn: u32,
        /// The address of its receive transport object in the card.
        pub tir_icm_addr: u64,
    }

    /// Where a completion queue and its registers are.
    #[abi(c = "struct mlx5dv_cq")]
    #[repr(C)]
    pub struct mlx5dv_cq {
        /// Its first byte.
        pub buf: *mut c_void,
        /// Its doorbell record, two words: the consumer index, then what it is armed with.
        pub dbrec: *mut u32,
        /// How many entries it holds, a power of two.
        pub cqe_cnt: u32,
        /// How many bytes an entry is, 64 or 128.
        pub cqe_size: u32,
        /// The page it is armed through.
        pub cq_uar: *mut c_void,
        /// Its number.
        pub cqn: u32,
        /// What more is asked for; no bit is defined.
        pub comp_mask: u64,
    }

    /// The pair `mlx5dv_init_obj` is asked about, and where to write the answer.
    #[abi(c = "__typeof__(((struct mlx5dv_obj *)0)->qp)")]
    #[repr(C)]
    pub struct mlx5dv_obj_qp {
        /// The queue pair.
        pub r#in: *mut ibv_qp,
        /// The answer.
        pub out: *mut mlx5dv_qp,
    }

    /// The completion queue `mlx5dv_init_obj` is asked about, and where to write the answer.
    #[abi(c = "__typeof__(((struct mlx5dv_obj *)0)->cq)")]
    #[repr(C)]
    pub struct mlx5dv_obj_cq {
        /// The completion queue.
        pub r#in: *mut ibv_cq,
        /// The answer.
        pub out: *mut mlx5dv_cq,
    }

    /// Another kind of object `mlx5dv_init_obj` can be asked about, which this crate does not
    /// declare.
    #[abi(c = "__typeof__(((struct mlx5dv_obj *)0)->srq)")]
    #[repr(C)]
    pub struct mlx5dv_obj_other {
        /// The object.
        pub r#in: *mut c_void,
        /// The answer.
        pub out: *mut c_void,
    }

    /// What `mlx5dv_init_obj` is asked: one field per kind of object, of which it reads those
    /// its `obj_type` names.
    #[abi(c = "struct mlx5dv_obj")]
    #[repr(C)]
    pub struct mlx5dv_obj {
        /// A queue pair.
        pub qp: mlx5dv_obj_qp,
        /// A completion queue.
        pub cq: mlx5dv_obj_cq,
        /// A shared receive queue.
        pub srq: mlx5dv_obj_other,
        /// A receive work queue.
        pub rwq: mlx5dv_obj_other,
        /// Device memory.
        pub dm: mlx5dv_obj_other,
        /// An address handle.
        pub ah: mlx5dv_obj_other,
        /// A protection domain.
        pub pd: mlx5dv_obj_other,
        /// An object made through the firmware's own commands.
        pub devx: mlx5dv_obj_other,
    }

    /// Which fields of an [`mlx5dv_obj`] are asked about.
    #[abi(c = "enum mlx5dv_obj_type", flags, prefix = "MLX5DV_OBJ_")]
    #[repr(transparent)]
    pub struct mlx5dv_obj_type(pub core::ffi::c_uint);

    impl mlx5dv_obj_type {
        /// The queue pair.
        pub const QP: Self = Self(1 << 0);
        /// The completion queue.
        pub const CQ: Self = Self(1 << 1);
    }
}
