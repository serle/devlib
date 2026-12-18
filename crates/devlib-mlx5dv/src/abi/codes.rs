// SPDX-License-Identifier: Linux-OpenIB
// Transcribed from rdma-core's `infiniband/mlx5dv.h`:
// Copyright (c) 2017 Mellanox Technologies, Inc.  All rights reserved.
// and `MLX5_CQ_SET_CI` and `MLX5_CQ_ARM_DB` from its `providers/mlx5/mlx5.h`:
// Copyright (c) 2012 Mellanox Technologies, Inc.  All rights reserved.
// Copyright (c) 2020 Intel Corporation.  All rights reserved.

//! What the words in a queue may hold.

use core::ffi::c_uint;

devlib::abi! {
    /// What a request asks for. The header gives the enum no name.
    #[abi(c = "unsigned int", prefix = "MLX5_OPCODE_")]
    #[repr(transparent)]
    pub struct mlx5_opcode(pub c_uint);

    impl mlx5_opcode {
        /// Nothing.
        pub const NOP: Self = Self(0x00);
        /// A write into the peer's memory.
        pub const RDMA_WRITE: Self = Self(0x08);
        /// A write that also takes a receive of the peer's, for its immediate.
        pub const RDMA_WRITE_IMM: Self = Self(0x09);
        /// A message into a receive of the peer's.
        pub const SEND: Self = Self(0x0a);
        /// A message with an immediate.
        pub const SEND_IMM: Self = Self(0x0b);
        /// A read of the peer's memory.
        pub const RDMA_READ: Self = Self(0x10);
        /// A compare-and-swap of 8 bytes of the peer's memory.
        pub const ATOMIC_CS: Self = Self(0x11);
        /// An add to 8 bytes of the peer's memory.
        pub const ATOMIC_FA: Self = Self(0x12);
    }

    /// What a completion is of. The header gives the enum no name.
    #[abi(c = "unsigned int", prefix = "MLX5_CQE_")]
    #[repr(transparent)]
    pub struct mlx5_cqe_opcode(pub c_uint);

    impl mlx5_cqe_opcode {
        /// A send request.
        pub const REQ: Self = Self(0);
        /// A receive, taken by a write with an immediate.
        pub const RESP_WR_IMM: Self = Self(1);
        /// A receive, taken by a message.
        pub const RESP_SEND: Self = Self(2);
        /// A receive, taken by a message with an immediate.
        pub const RESP_SEND_IMM: Self = Self(3);
        /// A receive, taken by a message that invalidated a key.
        pub const RESP_SEND_INV: Self = Self(4);
        /// The end of a queue that was resized.
        pub const RESIZE_CQ: Self = Self(5);
        /// No packet.
        pub const NO_PACKET: Self = Self(6);
        /// A failed signature check.
        pub const SIG_ERR: Self = Self(12);
        /// A send request that failed.
        pub const REQ_ERR: Self = Self(13);
        /// A receive that failed.
        pub const RESP_ERR: Self = Self(14);
        /// No completion: an entry the card has not written yet.
        pub const INVALID: Self = Self(15);
    }

    /// Why a request failed. The header gives the enum no name.
    #[abi(c = "unsigned int", prefix = "MLX5_CQE_SYNDROME_")]
    #[repr(transparent)]
    pub struct mlx5_cqe_syndrome(pub c_uint);

    impl mlx5_cqe_syndrome {
        /// A length this side or the card does not allow.
        pub const LOCAL_LENGTH_ERR: Self = Self(0x01);
        /// A request the card could not read.
        pub const LOCAL_QP_OP_ERR: Self = Self(0x02);
        /// This side's memory is not registered for it.
        pub const LOCAL_PROT_ERR: Self = Self(0x04);
        /// An earlier request failed, or the pair was moved to the error state.
        pub const WR_FLUSH_ERR: Self = Self(0x05);
        /// A window could not be bound.
        pub const MW_BIND_ERR: Self = Self(0x06);
        /// The peer's answer made no sense.
        pub const BAD_RESP_ERR: Self = Self(0x10);
        /// This side's memory refused what arrived.
        pub const LOCAL_ACCESS_ERR: Self = Self(0x11);
        /// The peer could not read the request.
        pub const REMOTE_INVAL_REQ_ERR: Self = Self(0x12);
        /// The peer's memory is not registered for it.
        pub const REMOTE_ACCESS_ERR: Self = Self(0x13);
        /// The peer could not carry it out.
        pub const REMOTE_OP_ERR: Self = Self(0x14);
        /// The peer did not answer.
        pub const TRANSPORT_RETRY_EXC_ERR: Self = Self(0x15);
        /// The peer had no receive posted.
        pub const RNR_RETRY_EXC_ERR: Self = Self(0x16);
        /// The peer gave up.
        pub const REMOTE_ABORTED_ERR: Self = Self(0x22);
    }

    /// The bits of [`mlx5_wqe_ctrl_seg::fm_ce_se`](super::mlx5_wqe_ctrl_seg).
    /// The header gives the enum no name.
    #[abi(c = "unsigned int", flags, prefix = "MLX5_WQE_CTRL_")]
    #[repr(transparent)]
    pub struct mlx5_wqe_ctrl(pub c_uint);

    impl mlx5_wqe_ctrl {
        /// Writes a completion when the request succeeds.
        pub const CQ_UPDATE: Self = Self(2 << 2);
        /// Marks the peer's receive solicited.
        pub const SOLICITED: Self = Self(1 << 1);
        /// Starts after every earlier read and atomic has ended.
        pub const FENCE: Self = Self(4 << 5);
    }
}

/// The word of a queue pair's doorbell record that says how far its receive queue is filled.
pub const MLX5_RCV_DBR: usize = 0;
/// The word of a queue pair's doorbell record that says how far its send queue is filled.
pub const MLX5_SND_DBR: usize = 1;
/// The word of a completion queue's doorbell record that holds the consumer index. The
/// provider's own: no public header declares it.
pub const MLX5_CQ_SET_CI: usize = 0;
/// The word of a completion queue's doorbell record that says what it is armed with. The
/// provider's own, as [`MLX5_CQ_SET_CI`].
pub const MLX5_CQ_ARM_DB: usize = 1;
/// How many bytes a block of a send queue is.
pub const MLX5_SEND_WQE_BB: usize = 64;
/// Marks, in a data segment's byte count, data that follows in the request itself.
pub const MLX5_INLINE_SEG: u32 = 0x8000_0000;
/// The bit of a completion's `op_own` that says which lap of the queue it is of.
pub const MLX5_CQE_OWNER_MASK: u8 = 1;
/// What a completion's `op_own` holds, in the two bits that say where its data is, for data in
/// its first 32 bytes.
pub const MLX5_INLINE_SCATTER_32: u8 = 0x4;
/// Where the word a completion queue is armed with is, in its page.
pub const MLX5_CQ_DOORBELL: usize = 0x20;
/// Arms a completion queue for its next completion.
pub const MLX5_CQ_DB_REQ_NOT: u32 = 0;
/// Arms a completion queue for its next solicited or failed completion.
pub const MLX5_CQ_DB_REQ_NOT_SOL: u32 = 1 << 24;
