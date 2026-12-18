// SPDX-License-Identifier: Linux-OpenIB
// The types here are transcribed from rdma-core's `infiniband/verbs.h`:
// Copyright (c) 2004, 2005 Topspin Communications.  All rights reserved.
// Copyright (c) 2004, 2011-2012 Intel Corporation.  All rights reserved.
// Copyright (c) 2005, 2006, 2007 Cisco Systems, Inc.  All rights reserved.
// Copyright (c) 2005 PathScale, Inc.  All rights reserved.
// Copyright (c) 2020 Intel Corporation.  All rights reserved.

//! Work requests and completions: what is posted to a queue, and what a completion queue
//! answers.

use core::ffi::{c_int, c_uint};

use super::{ibv_ah, ibv_mw, ibv_mw_bind_info};

devlib::abi! {
    /// One piece of a request's memory, inside a registered region.
    #[abi(c = "struct ibv_sge")]
    #[repr(C)]
    pub struct ibv_sge {
        /// Where the piece starts.
        pub addr: u64,
        /// Its length in bytes.
        pub length: u32,
        /// The region's local key.
        pub lkey: u32,
    }

    /// What a send request does.
    #[abi(c = "enum ibv_wr_opcode", prefix = "IBV_WR_")]
    #[repr(transparent)]
    pub struct ibv_wr_opcode(pub c_uint);

    impl ibv_wr_opcode {
        /// Writes the peer's memory.
        pub const RDMA_WRITE: Self = Self(0);
        /// Writes the peer's memory, and completes a receive of the peer's with a word.
        pub const RDMA_WRITE_WITH_IMM: Self = Self(1);
        /// Sends to a receive request of the peer's.
        pub const SEND: Self = Self(2);
        /// Sends, with a word.
        pub const SEND_WITH_IMM: Self = Self(3);
        /// Reads the peer's memory.
        pub const RDMA_READ: Self = Self(4);
        /// Compares and swaps 8 bytes of the peer's memory.
        pub const ATOMIC_CMP_AND_SWP: Self = Self(5);
        /// Adds to 8 bytes of the peer's memory.
        pub const ATOMIC_FETCH_AND_ADD: Self = Self(6);
        /// Invalidates a local key.
        pub const LOCAL_INV: Self = Self(7);
        /// Binds a memory window.
        pub const BIND_MW: Self = Self(8);
        /// Sends, and invalidates a key of the peer's.
        pub const SEND_WITH_INV: Self = Self(9);
        /// Sends one segment-offload frame.
        pub const TSO: Self = Self(10);
        /// The provider's own.
        pub const DRIVER1: Self = Self(11);
        /// Flushes the peer's memory.
        pub const FLUSH: Self = Self(14);
        /// Writes 8 bytes of the peer's memory atomically.
        pub const ATOMIC_WRITE: Self = Self(15);
    }

    /// How a send request is treated.
    #[abi(c = "enum ibv_send_flags", flags, prefix = "IBV_SEND_")]
    #[repr(transparent)]
    pub struct ibv_send_flags(pub c_uint);

    impl ibv_send_flags {
        /// Waits for earlier reads and atomics to complete.
        pub const FENCE: Self = Self(1);
        /// Its completion is reported even when it succeeds.
        pub const SIGNALED: Self = Self(1 << 1);
        /// Wakes a peer waiting for solicited completions only.
        pub const SOLICITED: Self = Self(1 << 2);
        /// The bytes are copied into the request, so no region is needed.
        pub const INLINE: Self = Self(1 << 3);
        /// The device computes the IP checksum.
        pub const IP_CSUM: Self = Self(1 << 4);
    }

    /// The peer's memory an RDMA read or write names.
    #[abi(c = "__typeof__(((struct ibv_send_wr *)0)->wr.rdma)")]
    #[repr(C)]
    pub struct ibv_send_wr_rdma {
        /// The address, in the peer's region.
        pub remote_addr: u64,
        /// The peer region's remote key.
        pub rkey: u32,
    }

    /// What an atomic operation names.
    #[abi(c = "__typeof__(((struct ibv_send_wr *)0)->wr.atomic)")]
    #[repr(C)]
    pub struct ibv_send_wr_atomic {
        /// The address, in the peer's region.
        pub remote_addr: u64,
        /// The value compared with, or added.
        pub compare_add: u64,
        /// The value swapped in.
        pub swap: u64,
        /// The peer region's remote key.
        pub rkey: u32,
    }

    /// Where a datagram goes.
    #[abi(c = "__typeof__(((struct ibv_send_wr *)0)->wr.ud)")]
    #[repr(C)]
    pub struct ibv_send_wr_ud {
        /// The path to the peer.
        pub ah: *mut ibv_ah,
        /// The peer's queue pair number.
        pub remote_qpn: u32,
        /// The peer's queue key.
        pub remote_qkey: u32,
    }

    /// What a send request names beyond its own memory, by opcode.
    #[abi(c = "__typeof__(((struct ibv_send_wr *)0)->wr)")]
    #[repr(C)]
    pub union ibv_send_wr_wr {
        /// For an RDMA read or write.
        pub rdma: ibv_send_wr_rdma,
        /// For an atomic operation.
        pub atomic: ibv_send_wr_atomic,
        /// For a datagram.
        pub ud: ibv_send_wr_ud,
    }

    /// The shared receive queue an XRC send names.
    #[abi(c = "__typeof__(((struct ibv_send_wr *)0)->qp_type.xrc)")]
    #[repr(C)]
    pub struct ibv_send_wr_xrc {
        /// The peer's shared receive queue number.
        pub remote_srqn: u32,
    }

    /// What a send request names by its queue pair's type.
    #[abi(c = "__typeof__(((struct ibv_send_wr *)0)->qp_type)")]
    #[repr(C)]
    pub union ibv_send_wr_qp_type {
        /// For an XRC queue pair.
        pub xrc: ibv_send_wr_xrc,
    }

    /// A send request: one link of the chain `post_send` takes.
    #[abi(c = "struct ibv_send_wr")]
    #[repr(C)]
    pub struct ibv_send_wr {
        /// The caller's word, handed back in the completion.
        pub wr_id: u64,
        /// The next request of the chain, or null.
        pub next: *mut ibv_send_wr,
        /// The request's memory: `num_sge` pieces.
        pub sg_list: *mut ibv_sge,
        /// How many pieces.
        pub num_sge: c_int,
        /// What the request does.
        pub opcode: ibv_wr_opcode,
        /// The [`ibv_send_flags`] of the request.
        pub send_flags: c_uint,
        /// The word sent with a `_WITH_IMM` opcode, in network byte order; the key an `_INV`
        /// opcode invalidates.
        pub imm_data: u32,
        /// What the request names beyond its own memory.
        pub wr: ibv_send_wr_wr,
        /// What it names by its queue pair's type.
        pub qp_type: ibv_send_wr_qp_type,
        /// The arguments of a memory-window bind (`BIND_MW`): in C a union with no name, of
        /// `bind_mw` and the segment-offload send's `tso`, which this crate does not name.
        #[abi(anonymous)]
        pub bind_mw: ibv_send_wr_bind_mw,
    }

    /// A type 2 window's bind, as a send request carries it.
    #[abi(c = "__typeof__(((struct ibv_send_wr *)0)->bind_mw)")]
    #[repr(C)]
    pub struct ibv_send_wr_bind_mw {
        /// The window.
        pub mw: *mut ibv_mw,
        /// The key the bind gives the window: the allocated key with a new low byte,
        /// `inc_rkey`.
        pub rkey: u32,
        /// The range and the peer's rights.
        pub bind_info: ibv_mw_bind_info,
    }

    /// A receive request: one link of the chain `post_recv` takes.
    #[abi(c = "struct ibv_recv_wr")]
    #[repr(C)]
    pub struct ibv_recv_wr {
        /// The caller's word, handed back in the completion.
        pub wr_id: u64,
        /// The next request of the chain, or null.
        pub next: *mut ibv_recv_wr,
        /// Where the message is received: `num_sge` pieces.
        pub sg_list: *mut ibv_sge,
        /// How many pieces.
        pub num_sge: c_int,
    }

    /// How a request ended.
    #[abi(c = "enum ibv_wc_status", prefix = "IBV_WC_")]
    #[repr(transparent)]
    pub struct ibv_wc_status(pub c_uint);

    impl ibv_wc_status {
        /// The request completed.
        pub const SUCCESS: Self = Self(0);
        /// A message longer than the receive request's memory, or than the port allows.
        pub const LOC_LEN_ERR: Self = Self(1);
        /// A request the queue pair cannot take.
        pub const LOC_QP_OP_ERR: Self = Self(2);
        /// An end-to-end context error.
        pub const LOC_EEC_OP_ERR: Self = Self(3);
        /// A local key that does not cover the request's memory.
        pub const LOC_PROT_ERR: Self = Self(4);
        /// The queue pair went to the error state before the request completed: it ended
        /// without success, a receive may hold bytes the card already placed, and a send or
        /// write may have reached the far end. A pair broken by an error completion flushes
        /// the rest after it; one moved to the error state otherwise (by the program, or by a
        /// fatal async event) shows only flushes.
        pub const WR_FLUSH_ERR: Self = Self(5);
        /// A memory window bind failed.
        pub const MW_BIND_ERR: Self = Self(6);
        /// An unexpected reply from the peer.
        pub const BAD_RESP_ERR: Self = Self(7);
        /// A local key without the access the request needs.
        pub const LOC_ACCESS_ERR: Self = Self(8);
        /// The peer refused the request as invalid.
        pub const REM_INV_REQ_ERR: Self = Self(9);
        /// The peer's key does not allow the access.
        pub const REM_ACCESS_ERR: Self = Self(10);
        /// The peer could not complete the request.
        pub const REM_OP_ERR: Self = Self(11);
        /// The peer did not acknowledge within the retry count.
        pub const RETRY_EXC_ERR: Self = Self(12);
        /// The peer had no receive request within the retry count.
        pub const RNR_RETRY_EXC_ERR: Self = Self(13);
        /// A reliable-datagram domain violation.
        pub const LOC_RDD_VIOL_ERR: Self = Self(14);
        /// The peer refused an RDMA read as invalid.
        pub const REM_INV_RD_REQ_ERR: Self = Self(15);
        /// The peer aborted the operation.
        pub const REM_ABORT_ERR: Self = Self(16);
        /// An invalid end-to-end context number.
        pub const INV_EECN_ERR: Self = Self(17);
        /// An invalid end-to-end context state.
        pub const INV_EEC_STATE_ERR: Self = Self(18);
        /// A transport error the queue pair cannot recover from.
        pub const FATAL_ERR: Self = Self(19);
        /// The response timed out.
        pub const RESP_TIMEOUT_ERR: Self = Self(20);
        /// Another error.
        pub const GENERAL_ERR: Self = Self(21);
        /// A tag-matching error.
        pub const TM_ERR: Self = Self(22);
        /// A tag-matching rendezvous was left incomplete.
        pub const TM_RNDV_INCOMPLETE: Self = Self(23);
    }

    /// What a completion is of. A receive has the bit [`RECV`](Self::RECV) set.
    #[abi(c = "enum ibv_wc_opcode", prefix = "IBV_WC_")]
    #[repr(transparent)]
    pub struct ibv_wc_opcode(pub c_uint);

    impl ibv_wc_opcode {
        /// A send.
        pub const SEND: Self = Self(0);
        /// An RDMA write.
        pub const RDMA_WRITE: Self = Self(1);
        /// An RDMA read.
        pub const RDMA_READ: Self = Self(2);
        /// A compare and swap.
        pub const COMP_SWAP: Self = Self(3);
        /// A fetch and add.
        pub const FETCH_ADD: Self = Self(4);
        /// A memory window bind.
        pub const BIND_MW: Self = Self(5);
        /// A local invalidate.
        pub const LOCAL_INV: Self = Self(6);
        /// A segment-offload send.
        pub const TSO: Self = Self(7);
        /// A flush.
        pub const FLUSH: Self = Self(8);
        /// An atomic write.
        pub const ATOMIC_WRITE: Self = Self(9);
        /// A receive.
        pub const RECV: Self = Self(1 << 7);
        /// A receive completed by the peer's RDMA write with a word.
        pub const RECV_RDMA_WITH_IMM: Self = Self((1 << 7) + 1);
    }

    /// What else a completion carries.
    #[abi(c = "enum ibv_wc_flags", flags, prefix = "IBV_WC_")]
    #[repr(transparent)]
    pub struct ibv_wc_flags(pub c_uint);

    impl ibv_wc_flags {
        /// A global routing header precedes the message.
        pub const GRH: Self = Self(1);
        /// `imm_data` holds the word sent.
        pub const WITH_IMM: Self = Self(1 << 1);
        /// The device checked the IP checksum.
        pub const IP_CSUM_OK: Self = Self(1 << 2);
        /// `imm_data` holds the key invalidated.
        pub const WITH_INV: Self = Self(1 << 3);
    }

    /// A completion: how one request ended.
    #[abi(c = "struct ibv_wc")]
    #[repr(C)]
    pub struct ibv_wc {
        /// The request's word.
        pub wr_id: u64,
        /// How it ended. Unless this is `SUCCESS`, only `wr_id`, `status`, `qp_num` and
        /// `vendor_err` mean anything.
        pub status: ibv_wc_status,
        /// What the request was.
        pub opcode: ibv_wc_opcode,
        /// The provider's own code for a failure.
        pub vendor_err: u32,
        /// How many bytes were received.
        pub byte_len: u32,
        /// The word received, in network byte order, or the key invalidated, as `wc_flags` says.
        pub imm_data: u32,
        /// The local queue pair.
        pub qp_num: u32,
        /// The sender's queue pair, for a datagram.
        pub src_qp: u32,
        /// The [`ibv_wc_flags`] of the completion.
        pub wc_flags: c_uint,
        /// The partition key index, for a datagram of the management queue pair.
        pub pkey_index: u16,
        /// The sender's LID, for a datagram.
        pub slid: u16,
        /// The service level, for a datagram.
        pub sl: u8,
        /// The path bits of the destination LID, for a datagram.
        pub dlid_path_bits: u8,
    }
}
