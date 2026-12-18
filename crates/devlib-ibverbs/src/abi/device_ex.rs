// SPDX-License-Identifier: Linux-OpenIB
// The types here are transcribed from rdma-core's `infiniband/verbs.h`:
// Copyright (c) 2004, 2005 Topspin Communications.  All rights reserved.
// Copyright (c) 2004, 2011-2012 Intel Corporation.  All rights reserved.
// Copyright (c) 2005, 2006, 2007 Cisco Systems, Inc.  All rights reserved.
// Copyright (c) 2005 PathScale, Inc.  All rights reserved.

//! What a device can do beyond the first ABI (`ibv_query_device_ex`), and the advice a
//! region can be given (`ibv_advise_mr`).

use core::ffi::c_uint;

use super::ibv_device_attr;

devlib::abi! {
    /// What `ibv_query_device_ex` is asked: no field of it is defined yet, so `comp_mask` is 0.
    #[abi(c = "struct ibv_query_device_ex_input")]
    #[repr(C)]
    pub struct ibv_query_device_ex_input {
        /// Which of the input's fields are set: 0.
        pub comp_mask: u32,
    }

    /// On-demand paging, per transport: which operations may fault (`ibv_odp_transport_cap_bits`).
    #[abi(c = "__typeof__(((struct ibv_odp_caps *)0)->per_transport_caps)")]
    #[repr(C)]
    pub struct ibv_odp_per_transport_caps {
        /// Over a reliable connection.
        pub rc_odp_caps: u32,
        /// Over an unreliable connection.
        pub uc_odp_caps: u32,
        /// Over unreliable datagrams.
        pub ud_odp_caps: u32,
    }

    /// On-demand paging: registered memory that the device faults in as it is touched.
    #[abi(c = "struct ibv_odp_caps")]
    #[repr(C)]
    pub struct ibv_odp_caps {
        /// `ibv_odp_general_caps`: supported at all, and for the whole address space.
        pub general_caps: u64,
        /// Per transport.
        pub per_transport_caps: ibv_odp_per_transport_caps,
    }

    /// Segmentation offload.
    #[abi(c = "struct ibv_tso_caps")]
    #[repr(C)]
    pub struct ibv_tso_caps {
        /// The largest payload offloaded, in bytes.
        pub max_tso: u32,
        /// The queue pair types it is offered on, a bit per `ibv_qp_type`.
        pub supported_qpts: u32,
    }

    /// Receive-side scaling.
    #[abi(c = "struct ibv_rss_caps")]
    #[repr(C)]
    pub struct ibv_rss_caps {
        /// The queue pair types it is offered on.
        pub supported_qpts: u32,
        /// The most indirection tables.
        pub max_rwq_indirection_tables: u32,
        /// The largest indirection table.
        pub max_rwq_indirection_table_size: u32,
        /// The fields a hash may cover (`ibv_rx_hash_fields`).
        pub rx_hash_fields_mask: u64,
        /// The hash functions (`ibv_rx_hash_function_flags`).
        pub rx_hash_function: u8,
    }

    /// Rate limits a queue pair may be given.
    #[abi(c = "struct ibv_packet_pacing_caps")]
    #[repr(C)]
    pub struct ibv_packet_pacing_caps {
        /// The lowest rate, in kbit/s.
        pub qp_rate_limit_min: u32,
        /// The highest rate, in kbit/s.
        pub qp_rate_limit_max: u32,
        /// The queue pair types it is offered on.
        pub supported_qpts: u32,
    }

    /// Tag matching.
    #[abi(c = "struct ibv_tm_caps")]
    #[repr(C)]
    pub struct ibv_tm_caps {
        /// The largest rendezvous header.
        pub max_rndv_hdr_size: u32,
        /// The most tagged buffers in a matching list.
        pub max_num_tags: u32,
        /// `ibv_tm_cap_flags`.
        pub flags: u32,
        /// The most list operations out at once.
        pub max_ops: u32,
        /// The most scatter-gather entries of a tagged buffer.
        pub max_sge: u32,
    }

    /// Completion moderation.
    #[abi(c = "struct ibv_cq_moderation_caps")]
    #[repr(C)]
    pub struct ibv_cq_moderation_caps {
        /// The most completions one event may wait for.
        pub max_cq_count: u16,
        /// The longest wait, in microseconds.
        pub max_cq_period: u16,
    }

    /// Atomic operations a PCI device may make, a bit per operand size each.
    #[abi(c = "struct ibv_pci_atomic_caps")]
    #[repr(C)]
    pub struct ibv_pci_atomic_caps {
        /// Fetch and add.
        pub fetch_add: u16,
        /// Swap.
        pub swap: u16,
        /// Compare and swap.
        pub compare_swap: u16,
    }

    /// What a device can do, as `ibv_query_device_ex` answers: the first ABI's attributes and
    /// what came after. A provider fills as many bytes as it knows and zeroes none of the rest.
    #[abi(c = "struct ibv_device_attr_ex")]
    #[repr(C)]
    pub struct ibv_device_attr_ex {
        /// What `ibv_query_device` answers.
        pub orig_attr: ibv_device_attr,
        /// Which of the later fields the provider filled.
        pub comp_mask: u32,
        /// On-demand paging.
        pub odp_caps: ibv_odp_caps,
        /// Which bits of a completion's timestamp count.
        pub completion_timestamp_mask: u64,
        /// The clock a timestamp counts, in kHz.
        pub hca_core_clock: u64,
        /// `ibv_device_cap_flags` and the extended bits.
        pub device_cap_flags_ex: u64,
        /// Segmentation offload.
        pub tso_caps: ibv_tso_caps,
        /// Receive-side scaling.
        pub rss_caps: ibv_rss_caps,
        /// The most receive work queues.
        pub max_wq_type_rq: u32,
        /// Rate limits.
        pub packet_pacing_caps: ibv_packet_pacing_caps,
        /// `ibv_raw_packet_caps`.
        pub raw_packet_caps: u32,
        /// Tag matching.
        pub tm_caps: ibv_tm_caps,
        /// Completion moderation.
        pub cq_mod_caps: ibv_cq_moderation_caps,
        /// The most device memory one allocation may have, in bytes.
        pub max_dm_size: u64,
        /// PCI atomics.
        pub pci_atomic_caps: ibv_pci_atomic_caps,
        /// On-demand paging over extended reliable connections.
        pub xrc_odp_caps: u32,
        /// How many physical ports, where there are more than 255.
        pub phys_port_cnt_ex: u32,
    }

    /// What `ibv_advise_mr` asks of the device for a range of a region.
    #[abi(c = "enum ib_uverbs_advise_mr_advice", prefix = "IB_UVERBS_ADVISE_MR_ADVICE_")]
    #[repr(transparent)]
    pub struct ibv_advise_mr_advice(pub c_uint);

    impl ibv_advise_mr_advice {
        /// Fault the pages in for reading.
        pub const PREFETCH: Self = Self(0);
        /// Fault the pages in for writing.
        pub const PREFETCH_WRITE: Self = Self(1);
        /// Map the pages that are present, and fault none in.
        pub const PREFETCH_NO_FAULT: Self = Self(2);
    }
}

/// `ibv_advise_mr`'s one flag: return when the advice has been carried out, not when queued.
pub const IBV_ADVISE_MR_FLAG_FLUSH: u32 = 1;
