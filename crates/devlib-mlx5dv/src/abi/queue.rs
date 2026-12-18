// SPDX-License-Identifier: Linux-OpenIB
// Transcribed from rdma-core's `infiniband/mlx5dv.h`:
// Copyright (c) 2017 Mellanox Technologies, Inc.  All rights reserved.

//! The words in a queue: the segments of a send request, and a completion.
//!
//! A send request is a control segment and the segments its opcode needs, each 16 bytes, in
//! blocks of 64. The card calls it a WQE, and a completion a CQE.

use core::ffi::c_ulonglong;

devlib::abi! {
    /// The first segment of every request.
    #[abi(c = "struct mlx5_wqe_ctrl_seg")]
    #[repr(C)]
    pub struct mlx5_wqe_ctrl_seg {
        /// An opcode modifier (8 bits), the index of the request's first block (16), the opcode
        /// (8).
        pub opmod_idx_opcode: u32,
        /// The queue pair's number (24 bits), and how many segments the request has (8).
        pub qpn_ds: u32,
        /// The request's checksum, for a pair created to want one.
        pub signature: u8,
        /// A stream of a dynamically connected pair: a `__be16` at an odd offset.
        pub dci_stream_channel_id: [u8; 2],
        /// How it is fenced, whether it completes, whether it is solicited
        /// (`MLX5_WQE_CTRL_*`).
        pub fm_ce_se: u8,
        /// The immediate it carries.
        pub imm: u32,
    }

    /// A range of registered memory on this side.
    #[abi(c = "struct mlx5_wqe_data_seg")]
    #[repr(C)]
    pub struct mlx5_wqe_data_seg {
        /// How many bytes; bit 31 marks data that is in the request.
        pub byte_count: u32,
        /// The registration's key.
        pub lkey: u32,
        /// Where it starts, as the card knows the registration.
        pub addr: c_ulonglong,
    }

    /// Where on the peer's side.
    #[abi(c = "struct mlx5_wqe_raddr_seg")]
    #[repr(C)]
    pub struct mlx5_wqe_raddr_seg {
        /// Where it starts, as the peer's card knows the registration.
        pub raddr: c_ulonglong,
        /// The peer registration's key.
        pub rkey: u32,
        /// Zero.
        pub reserved: u32,
    }

    /// An atomic's operands.
    #[abi(c = "struct mlx5_wqe_atomic_seg")]
    #[repr(C)]
    pub struct mlx5_wqe_atomic_seg {
        /// What is stored, or added.
        pub swap_add: c_ulonglong,
        /// What is compared; zero for an add.
        pub compare: c_ulonglong,
    }

    /// The head of data carried in the request itself.
    #[abi(c = "struct mlx5_wqe_inl_data_seg")]
    #[repr(C)]
    pub struct mlx5_wqe_inl_data_seg {
        /// How many bytes follow, with [`MLX5_INLINE_SEG`](super::MLX5_INLINE_SEG).
        pub byte_count: u32,
    }

    /// A completion.
    #[abi(c = "struct mlx5_cqe64")]
    #[repr(C)]
    pub struct mlx5_cqe64 {
        /// Data the card put here ([`MLX5_INLINE_SCATTER_32`](super::MLX5_INLINE_SCATTER_32)), or
        /// what it says of a received packet: in C a union with no name.
        #[abi(anonymous)]
        pub tm_cqe: [u32; 8],
        /// The shared receive queue's number.
        pub srqn_uidx: u32,
        /// The immediate, or the key that was invalidated.
        pub imm_inval_pkey: u32,
        /// Whose completion it is, beyond the queues.
        pub app: u8,
        /// That one's operation.
        pub app_op: u8,
        /// That one's word.
        pub app_info: u16,
        /// How many bytes were moved.
        pub byte_cnt: u32,
        /// The card's clock.
        pub timestamp: c_ulonglong,
        /// The opcode of the request (8 bits) and the queue pair's number (24).
        pub sop_drop_qpn: u32,
        /// The index of the completed request's first block.
        pub wqe_counter: u16,
        /// The completion's checksum.
        pub signature: u8,
        /// The completion's opcode (4 bits), where its data is (2), whether it was solicited
        /// (1), and whose it is (1).
        pub op_own: u8,
    }

    /// A completion that says a request failed.
    #[abi(c = "struct mlx5_err_cqe")]
    #[repr(C)]
    pub struct mlx5_err_cqe {
        /// Reserved.
        pub rsvd0: [u8; 32],
        /// The shared receive queue's number.
        pub srqn: u32,
        /// Reserved.
        pub rsvd1: [u8; 18],
        /// The firmware's own code.
        pub vendor_err_synd: u8,
        /// Why it failed.
        pub syndrome: u8,
        /// The opcode of the request (8 bits) and the queue pair's number (24).
        pub s_wqe_opcode_qpn: u32,
        /// The index of the failed request's first block.
        pub wqe_counter: u16,
        /// The completion's checksum.
        pub signature: u8,
        /// As [`mlx5_cqe64::op_own`].
        pub op_own: u8,
    }
}
