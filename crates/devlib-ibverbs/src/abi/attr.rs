// SPDX-License-Identifier: Linux-OpenIB
// The types here are transcribed from rdma-core's `infiniband/verbs.h`:
// Copyright (c) 2004, 2005 Topspin Communications.  All rights reserved.
// Copyright (c) 2004, 2011-2012 Intel Corporation.  All rights reserved.
// Copyright (c) 2005, 2006, 2007 Cisco Systems, Inc.  All rights reserved.
// Copyright (c) 2005 PathScale, Inc.  All rights reserved.
// Copyright (c) 2020 Intel Corporation.  All rights reserved.

//! Attributes: what a queue pair, a shared receive queue, an address handle and a port are
//! created with, moved by and asked for; and the events a device reports.

use core::ffi::{c_int, c_uint, c_void};

use super::{ibv_cq, ibv_gid, ibv_qp, ibv_srq};

devlib::abi! {
    /// Whether the library keeps registered memory whole across `fork`.
    #[abi(c = "enum ibv_fork_status", prefix = "IBV_FORK_")]
    #[repr(transparent)]
    pub struct ibv_fork_status(pub c_uint);

    impl ibv_fork_status {
        /// It does not: `ibv_fork_init` was not called.
        pub const DISABLED: Self = Self(0);
        /// It does.
        pub const ENABLED: Self = Self(1);
        /// The kernel does, so `ibv_fork_init` is not needed.
        pub const UNNEEDED: Self = Self(2);
    }

    /// What kind of address a GID table entry is.
    #[abi(c = "enum ibv_gid_type", prefix = "IBV_GID_TYPE_")]
    #[repr(transparent)]
    pub struct ibv_gid_type(pub c_uint);

    impl ibv_gid_type {
        /// InfiniBand.
        pub const IB: Self = Self(0);
        /// RoCE version 1: Ethernet frames.
        pub const ROCE_V1: Self = Self(1);
        /// RoCE version 2: UDP over IP.
        pub const ROCE_V2: Self = Self(2);
    }

    /// A path's largest payload.
    #[abi(c = "enum ibv_mtu", prefix = "IBV_")]
    #[repr(transparent)]
    pub struct ibv_mtu(pub c_uint);

    impl ibv_mtu {
        /// 256 bytes.
        pub const MTU_256: Self = Self(1);
        /// 512 bytes.
        pub const MTU_512: Self = Self(2);
        /// 1024 bytes.
        pub const MTU_1024: Self = Self(3);
        /// 2048 bytes.
        pub const MTU_2048: Self = Self(4);
        /// 4096 bytes.
        pub const MTU_4096: Self = Self(5);
    }

    /// A port's logical state.
    #[abi(c = "enum ibv_port_state", prefix = "IBV_PORT_")]
    #[repr(transparent)]
    pub struct ibv_port_state(pub c_uint);

    impl ibv_port_state {
        /// No change.
        pub const NOP: Self = Self(0);
        /// The link is down.
        pub const DOWN: Self = Self(1);
        /// The link is up and the port is not configured.
        pub const INIT: Self = Self(2);
        /// Configured, not yet active.
        pub const ARMED: Self = Self(3);
        /// Active: traffic flows.
        pub const ACTIVE: Self = Self(4);
        /// Active, with the link briefly lost.
        pub const ACTIVE_DEFER: Self = Self(5);
    }

    /// A queue pair's transport.
    #[abi(c = "enum ibv_qp_type", prefix = "IBV_QPT_")]
    #[repr(transparent)]
    pub struct ibv_qp_type(pub c_uint);

    impl ibv_qp_type {
        /// Reliable connection.
        pub const RC: Self = Self(2);
        /// Unreliable connection.
        pub const UC: Self = Self(3);
        /// Unreliable datagram.
        pub const UD: Self = Self(4);
        /// Raw Ethernet frames.
        pub const RAW_PACKET: Self = Self(8);
        /// The sending side of an XRC connection.
        pub const XRC_SEND: Self = Self(9);
        /// The receiving side of an XRC connection.
        pub const XRC_RECV: Self = Self(10);
        /// The provider's own.
        pub const DRIVER: Self = Self(0xff);
    }

    /// A queue pair's state.
    #[abi(c = "enum ibv_qp_state", prefix = "IBV_QPS_")]
    #[repr(transparent)]
    pub struct ibv_qp_state(pub c_uint);

    impl ibv_qp_state {
        /// As created: nothing is posted or processed.
        pub const RESET: Self = Self(0);
        /// Receive requests may be posted.
        pub const INIT: Self = Self(1);
        /// Ready to receive.
        pub const RTR: Self = Self(2);
        /// Ready to send.
        pub const RTS: Self = Self(3);
        /// The send queue is drained.
        pub const SQD: Self = Self(4);
        /// A send failed; the receive queue still runs.
        pub const SQE: Self = Self(5);
        /// Every request is flushed.
        pub const ERR: Self = Self(6);
        /// Not known.
        pub const UNKNOWN: Self = Self(7);
    }

    /// A queue pair's path migration state.
    #[abi(c = "enum ibv_mig_state", prefix = "IBV_MIG_")]
    #[repr(transparent)]
    pub struct ibv_mig_state(pub c_uint);

    impl ibv_mig_state {
        /// On the primary path.
        pub const MIGRATED: Self = Self(0);
        /// Asking the peer to arm.
        pub const REARM: Self = Self(1);
        /// Ready to migrate.
        pub const ARMED: Self = Self(2);
    }

    /// Which fields of an [`ibv_qp_attr`] a modify sets or a query asks for.
    #[abi(c = "enum ibv_qp_attr_mask", flags, prefix = "IBV_QP_")]
    #[repr(transparent)]
    pub struct ibv_qp_attr_mask(pub c_uint);

    impl ibv_qp_attr_mask {
        /// `qp_state`.
        pub const STATE: Self = Self(1);
        /// `cur_qp_state`.
        pub const CUR_STATE: Self = Self(1 << 1);
        /// `en_sqd_async_notify`.
        pub const EN_SQD_ASYNC_NOTIFY: Self = Self(1 << 2);
        /// `qp_access_flags`.
        pub const ACCESS_FLAGS: Self = Self(1 << 3);
        /// `pkey_index`.
        pub const PKEY_INDEX: Self = Self(1 << 4);
        /// `port_num`.
        pub const PORT: Self = Self(1 << 5);
        /// `qkey`.
        pub const QKEY: Self = Self(1 << 6);
        /// `ah_attr`.
        pub const AV: Self = Self(1 << 7);
        /// `path_mtu`.
        pub const PATH_MTU: Self = Self(1 << 8);
        /// `timeout`.
        pub const TIMEOUT: Self = Self(1 << 9);
        /// `retry_cnt`.
        pub const RETRY_CNT: Self = Self(1 << 10);
        /// `rnr_retry`.
        pub const RNR_RETRY: Self = Self(1 << 11);
        /// `rq_psn`.
        pub const RQ_PSN: Self = Self(1 << 12);
        /// `max_rd_atomic`.
        pub const MAX_QP_RD_ATOMIC: Self = Self(1 << 13);
        /// `alt_ah_attr`, `alt_pkey_index`, `alt_port_num` and `alt_timeout`.
        pub const ALT_PATH: Self = Self(1 << 14);
        /// `min_rnr_timer`.
        pub const MIN_RNR_TIMER: Self = Self(1 << 15);
        /// `sq_psn`.
        pub const SQ_PSN: Self = Self(1 << 16);
        /// `max_dest_rd_atomic`.
        pub const MAX_DEST_RD_ATOMIC: Self = Self(1 << 17);
        /// `path_mig_state`.
        pub const PATH_MIG_STATE: Self = Self(1 << 18);
        /// `cap`.
        pub const CAP: Self = Self(1 << 19);
        /// `dest_qp_num`.
        pub const DEST_QPN: Self = Self(1 << 20);
        /// `rate_limit`.
        pub const RATE_LIMIT: Self = Self(1 << 25);
    }

    /// Which fields of an [`ibv_srq_attr`] a modify sets.
    #[abi(c = "enum ibv_srq_attr_mask", flags, prefix = "IBV_SRQ_")]
    #[repr(transparent)]
    pub struct ibv_srq_attr_mask(pub c_uint);

    impl ibv_srq_attr_mask {
        /// `max_wr`.
        pub const MAX_WR: Self = Self(1);
        /// `srq_limit`.
        pub const LIMIT: Self = Self(1 << 1);
    }

    /// What an asynchronous event reports.
    #[abi(c = "enum ibv_event_type", prefix = "IBV_EVENT_")]
    #[repr(transparent)]
    pub struct ibv_event_type(pub c_uint);

    impl ibv_event_type {
        /// A completion queue overran or failed.
        pub const CQ_ERR: Self = Self(0);
        /// A queue pair failed and is in the error state.
        pub const QP_FATAL: Self = Self(1);
        /// A queue pair received an invalid request.
        pub const QP_REQ_ERR: Self = Self(2);
        /// A queue pair received a request its keys refuse.
        pub const QP_ACCESS_ERR: Self = Self(3);
        /// The first message arrived on a queue pair still in the ready-to-receive state.
        pub const COMM_EST: Self = Self(4);
        /// A send queue finished draining.
        pub const SQ_DRAINED: Self = Self(5);
        /// A queue pair migrated to its alternate path.
        pub const PATH_MIG: Self = Self(6);
        /// A path migration failed.
        pub const PATH_MIG_ERR: Self = Self(7);
        /// The device failed.
        pub const DEVICE_FATAL: Self = Self(8);
        /// A port became active.
        pub const PORT_ACTIVE: Self = Self(9);
        /// A port lost its link.
        pub const PORT_ERR: Self = Self(10);
        /// A port's LID changed.
        pub const LID_CHANGE: Self = Self(11);
        /// A port's partition key table changed.
        pub const PKEY_CHANGE: Self = Self(12);
        /// A port's subnet manager changed.
        pub const SM_CHANGE: Self = Self(13);
        /// A shared receive queue failed.
        pub const SRQ_ERR: Self = Self(14);
        /// A shared receive queue fell below its limit.
        pub const SRQ_LIMIT_REACHED: Self = Self(15);
        /// The last request of a queue pair on a shared receive queue was taken.
        pub const QP_LAST_WQE_REACHED: Self = Self(16);
        /// The subnet manager asks clients to register again.
        pub const CLIENT_REREGISTER: Self = Self(17);
        /// A port's GID table changed.
        pub const GID_CHANGE: Self = Self(18);
        /// A work queue failed.
        pub const WQ_FATAL: Self = Self(19);
    }

    /// How much a queue pair holds.
    #[abi(c = "struct ibv_qp_cap")]
    #[repr(C)]
    pub struct ibv_qp_cap {
        /// The most send requests outstanding.
        pub max_send_wr: u32,
        /// The most receive requests outstanding.
        pub max_recv_wr: u32,
        /// The most pieces of a send request.
        pub max_send_sge: u32,
        /// The most pieces of a receive request.
        pub max_recv_sge: u32,
        /// The most bytes a send request carries inline.
        pub max_inline_data: u32,
    }

    /// What a queue pair is created with. A successful create stores what was granted in `cap`.
    #[abi(c = "struct ibv_qp_init_attr")]
    #[repr(C)]
    pub struct ibv_qp_init_attr {
        /// A word of the caller's, kept in the queue pair.
        pub qp_context: *mut c_void,
        /// Where its send completions arrive.
        pub send_cq: *mut ibv_cq,
        /// Where its receive completions arrive.
        pub recv_cq: *mut ibv_cq,
        /// The shared receive queue it takes from, or null.
        pub srq: *mut ibv_srq,
        /// How much it holds.
        pub cap: ibv_qp_cap,
        /// Its transport.
        pub qp_type: ibv_qp_type,
        /// Non-zero: every send request's completion is reported.
        pub sq_sig_all: c_int,
    }

    /// A path across subnets, and every RoCE path: the peer's GID and the local one.
    #[abi(c = "struct ibv_global_route")]
    #[repr(C)]
    pub struct ibv_global_route {
        /// The peer's GID.
        pub dgid: ibv_gid,
        /// The flow label.
        pub flow_label: u32,
        /// The local GID, by its index in the port's table.
        pub sgid_index: u8,
        /// The hop limit.
        pub hop_limit: u8,
        /// The traffic class.
        pub traffic_class: u8,
    }

    /// A path to a peer.
    #[abi(c = "struct ibv_ah_attr")]
    #[repr(C)]
    pub struct ibv_ah_attr {
        /// The global route, used where `is_global` is set.
        pub grh: ibv_global_route,
        /// The peer's LID.
        pub dlid: u16,
        /// The service level.
        pub sl: u8,
        /// The path bits of the source LID.
        pub src_path_bits: u8,
        /// The most the path may send.
        pub static_rate: u8,
        /// Non-zero: `grh` is used. RoCE needs it.
        pub is_global: u8,
        /// The local port, from 1.
        pub port_num: u8,
    }

    /// A queue pair's attributes: the fields an [`ibv_qp_attr_mask`] names are set by a modify,
    /// or filled by a query.
    #[abi(c = "struct ibv_qp_attr")]
    #[repr(C)]
    pub struct ibv_qp_attr {
        /// The state to move to.
        pub qp_state: ibv_qp_state,
        /// The state the caller takes it to be in.
        pub cur_qp_state: ibv_qp_state,
        /// The path's largest payload.
        pub path_mtu: ibv_mtu,
        /// The path migration state.
        pub path_mig_state: ibv_mig_state,
        /// The queue key, for datagrams.
        pub qkey: u32,
        /// The first packet number expected.
        pub rq_psn: u32,
        /// The first packet number sent.
        pub sq_psn: u32,
        /// The peer's queue pair number.
        pub dest_qp_num: u32,
        /// What the peer may do: `ibv_access_flags`.
        pub qp_access_flags: c_uint,
        /// How much the pair holds.
        pub cap: ibv_qp_cap,
        /// The path to the peer.
        pub ah_attr: ibv_ah_attr,
        /// The alternate path.
        pub alt_ah_attr: ibv_ah_attr,
        /// The partition key, by index.
        pub pkey_index: u16,
        /// The alternate path's partition key.
        pub alt_pkey_index: u16,
        /// Non-zero: an event reports the drained send queue.
        pub en_sqd_async_notify: u8,
        /// Whether the send queue is draining.
        pub sq_draining: u8,
        /// The most RDMA reads and atomics outstanding as initiator.
        pub max_rd_atomic: u8,
        /// The most RDMA reads and atomics outstanding as target.
        pub max_dest_rd_atomic: u8,
        /// How long the peer waits after finding no receive request.
        pub min_rnr_timer: u8,
        /// The local port, from 1.
        pub port_num: u8,
        /// How long to wait for an acknowledgement: 4.096 microseconds times two to this power.
        pub timeout: u8,
        /// How many times a send is retried.
        pub retry_cnt: u8,
        /// How many times a send is retried after the peer had no receive request; 7 is forever.
        pub rnr_retry: u8,
        /// The alternate path's port.
        pub alt_port_num: u8,
        /// The alternate path's timeout.
        pub alt_timeout: u8,
        /// The send rate limit, in kbps.
        pub rate_limit: u32,
    }

    /// A shared receive queue's attributes.
    #[abi(c = "struct ibv_srq_attr")]
    #[repr(C)]
    pub struct ibv_srq_attr {
        /// The most receive requests outstanding.
        pub max_wr: u32,
        /// The most pieces of a request.
        pub max_sge: u32,
        /// The count below which an event is reported.
        pub srq_limit: u32,
    }

    /// What a shared receive queue is created with. A successful create stores what was granted
    /// in `attr`.
    #[abi(c = "struct ibv_srq_init_attr")]
    #[repr(C)]
    pub struct ibv_srq_init_attr {
        /// A word of the caller's, kept in the queue.
        pub srq_context: *mut c_void,
        /// Its attributes.
        pub attr: ibv_srq_attr,
    }

    /// A port's attributes.
    #[abi(c = "struct ibv_port_attr")]
    #[repr(C)]
    pub struct ibv_port_attr {
        /// The logical state.
        pub state: ibv_port_state,
        /// The largest payload the port supports.
        pub max_mtu: ibv_mtu,
        /// The largest payload in use.
        pub active_mtu: ibv_mtu,
        /// The length of the GID table.
        pub gid_tbl_len: c_int,
        /// The port's capabilities, one bit each.
        pub port_cap_flags: u32,
        /// The largest message.
        pub max_msg_sz: u32,
        /// The count of bad partition keys seen.
        pub bad_pkey_cntr: u32,
        /// The count of queue key violations.
        pub qkey_viol_cntr: u32,
        /// The length of the partition key table.
        pub pkey_tbl_len: u16,
        /// The port's LID.
        pub lid: u16,
        /// The subnet manager's LID.
        pub sm_lid: u16,
        /// The LID mask count.
        pub lmc: u8,
        /// The most virtual lanes.
        pub max_vl_num: u8,
        /// The subnet manager's service level.
        pub sm_sl: u8,
        /// The subnet timeout.
        pub subnet_timeout: u8,
        /// The initialisation the subnet manager did.
        pub init_type_reply: u8,
        /// The link width in use.
        pub active_width: u8,
        /// The link speed in use.
        pub active_speed: u8,
        /// The physical link state.
        pub phys_state: u8,
        /// The link layer: 1 InfiniBand, 2 Ethernet, 0 unspecified.
        pub link_layer: u8,
        /// The port's flags.
        pub flags: u8,
        /// More capabilities.
        pub port_cap_flags2: u16,
        /// The link speed in use, where the 8-bit field cannot say it.
        pub active_speed_ex: u32,
    }

    /// One entry of a port's GID table, as `ibv_query_gid_ex` stores it.
    #[abi(c = "struct ibv_gid_entry")]
    #[repr(C)]
    pub struct ibv_gid_entry {
        /// The address.
        pub gid: ibv_gid,
        /// Its index in the table.
        pub gid_index: u32,
        /// The port, from 1.
        pub port_num: u32,
        /// Its kind: an [`ibv_gid_type`].
        pub gid_type: u32,
        /// The network interface behind it, by index.
        pub ndev_ifindex: u32,
    }

    /// What an asynchronous event is about, by its type.
    #[abi(c = "__typeof__(((struct ibv_async_event *)0)->element)")]
    #[repr(C)]
    pub union ibv_async_event_element {
        /// The completion queue.
        pub cq: *mut ibv_cq,
        /// The queue pair.
        pub qp: *mut ibv_qp,
        /// The shared receive queue.
        pub srq: *mut ibv_srq,
        /// The work queue.
        pub wq: *mut c_void,
        /// The port, from 1.
        pub port_num: c_int,
    }

    /// An asynchronous event, as `ibv_get_async_event` stores it.
    #[abi(c = "struct ibv_async_event")]
    #[repr(C)]
    pub struct ibv_async_event {
        /// What the event is about.
        pub element: ibv_async_event_element,
        /// What it reports.
        pub event_type: ibv_event_type,
    }
}
