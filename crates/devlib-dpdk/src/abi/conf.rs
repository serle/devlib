// SPDX-License-Identifier: BSD-3-Clause
// Transcribed from DPDK's `rte_ethdev.h`:
// Copyright(c) 2010-2017 Intel Corporation

//! What configures a port and its queues.

use core::ffi::{c_uint, c_void};

use super::fast::rte_mempool;

devlib::abi! {
    /// How a port spreads received packets over its queues.
    #[abi(c = "enum rte_eth_rx_mq_mode", flags, prefix = "RTE_ETH_MQ_RX_")]
    #[repr(transparent)]
    pub struct rte_eth_rx_mq_mode(pub c_uint);

    impl rte_eth_rx_mq_mode {
        /// One queue's worth: no spreading.
        pub const NONE: Self = Self(0);
        /// Receive-side scaling.
        pub const RSS: Self = Self(1);
        /// Data-centre bridging.
        pub const DCB: Self = Self(2);
        /// Virtual machine device queues.
        pub const VMDQ_ONLY: Self = Self(4);
    }

    /// How a port picks a transmit queue.
    #[abi(c = "enum rte_eth_tx_mq_mode", prefix = "RTE_ETH_MQ_TX_")]
    #[repr(transparent)]
    pub struct rte_eth_tx_mq_mode(pub c_uint);

    impl rte_eth_tx_mq_mode {
        /// The caller picks.
        pub const NONE: Self = Self(0);
        /// Data-centre bridging.
        pub const DCB: Self = Self(1);
        /// Virtual machine device queues with data-centre bridging.
        pub const VMDQ_DCB: Self = Self(2);
        /// Virtual machine device queues.
        pub const VMDQ_ONLY: Self = Self(3);
    }

    /// How many pools virtual machine device queues are split into.
    #[abi(c = "enum rte_eth_nb_pools", prefix = "RTE_ETH_")]
    #[repr(transparent)]
    pub struct rte_eth_nb_pools(pub c_uint);

    impl rte_eth_nb_pools {
        /// 8 pools.
        #[abi(c = "RTE_ETH_8_POOLS")]
        pub const POOLS_8: Self = Self(8);
        /// 16 pools.
        #[abi(c = "RTE_ETH_16_POOLS")]
        pub const POOLS_16: Self = Self(16);
        /// 32 pools.
        #[abi(c = "RTE_ETH_32_POOLS")]
        pub const POOLS_32: Self = Self(32);
        /// 64 pools.
        #[abi(c = "RTE_ETH_64_POOLS")]
        pub const POOLS_64: Self = Self(64);
    }

    /// How many traffic classes data-centre bridging uses.
    #[abi(c = "enum rte_eth_nb_tcs", prefix = "RTE_ETH_")]
    #[repr(transparent)]
    pub struct rte_eth_nb_tcs(pub c_uint);

    impl rte_eth_nb_tcs {
        /// 4 classes.
        #[abi(c = "RTE_ETH_4_TCS")]
        pub const TCS_4: Self = Self(4);
        /// 8 classes.
        #[abi(c = "RTE_ETH_8_TCS")]
        pub const TCS_8: Self = Self(8);
    }

    /// The hash function of receive-side scaling.
    #[abi(c = "enum rte_eth_hash_function", prefix = "RTE_ETH_HASH_FUNCTION_")]
    #[repr(transparent)]
    pub struct rte_eth_hash_function(pub c_uint);

    impl rte_eth_hash_function {
        /// The driver's own.
        pub const DEFAULT: Self = Self(0);
        /// Toeplitz.
        pub const TOEPLITZ: Self = Self(1);
        /// A simple exclusive-or.
        pub const SIMPLE_XOR: Self = Self(2);
        /// Toeplitz that hashes both directions of a flow alike.
        pub const SYMMETRIC_TOEPLITZ: Self = Self(3);
        /// The same, by sorting the addresses first.
        pub const SYMMETRIC_TOEPLITZ_SORT: Self = Self(4);
    }

    /// How a port handles an error of its own.
    #[abi(c = "enum rte_eth_err_handle_mode", prefix = "RTE_ETH_ERROR_HANDLE_MODE_")]
    #[repr(transparent)]
    pub struct rte_eth_err_handle_mode(pub c_uint);

    impl rte_eth_err_handle_mode {
        /// It does nothing.
        pub const NONE: Self = Self(0);
        /// The application recovers, when told.
        pub const PASSIVE: Self = Self(1);
        /// The driver recovers, and says so.
        pub const PROACTIVE: Self = Self(2);
    }

    /// A port's receive configuration.
    #[abi(c = "struct rte_eth_rxmode")]
    #[repr(C)]
    pub struct rte_eth_rxmode {
        /// How packets are spread over the queues.
        pub mq_mode: rte_eth_rx_mq_mode,
        /// The largest packet's payload.
        pub mtu: u32,
        /// The largest packet large-receive offload may build.
        pub max_lro_pkt_size: u32,
        /// The receive offloads, for every queue.
        pub offloads: u64,
        /// Reserved.
        pub reserved_64s: [u64; 2],
        /// Reserved.
        pub reserved_ptrs: [*mut c_void; 2],
    }

    /// A port's transmit configuration.
    #[abi(c = "struct rte_eth_txmode")]
    #[repr(C)]
    pub struct rte_eth_txmode {
        /// How a transmit queue is picked.
        pub mq_mode: rte_eth_tx_mq_mode,
        /// The transmit offloads, for every queue.
        pub offloads: u64,
        /// The port's VLAN.
        pub pvid: u16,
        /// `hw_vlan_reject_tagged`, `hw_vlan_reject_untagged` and `hw_vlan_insert_pvid`, one
        /// bit each from the lowest.
        #[abi(bits)]
        pub hw_vlan: u8,
        /// Reserved.
        pub reserved_64s: [u64; 2],
        /// Reserved.
        pub reserved_ptrs: [*mut c_void; 2],
    }

    /// Receive-side scaling: the key, and which headers are hashed.
    #[abi(c = "struct rte_eth_rss_conf")]
    #[repr(C)]
    pub struct rte_eth_rss_conf {
        /// The key; null for the driver's own.
        pub rss_key: *mut u8,
        /// The key's length in bytes.
        pub rss_key_len: u8,
        /// Which headers are hashed.
        pub rss_hf: u64,
        /// The hash function.
        pub algorithm: rte_eth_hash_function,
    }

    /// One VLAN's pools, for virtual machine device queues.
    #[abi(c = "__typeof__(((struct rte_eth_vmdq_rx_conf *)0)->pool_map[0])")]
    #[repr(C)]
    pub struct rte_eth_vmdq_pool_map {
        /// The VLAN.
        pub vlan_id: u16,
        /// The pools that receive it, one bit each.
        pub pools: u64,
    }

    /// Virtual machine device queues with data-centre bridging, on receive.
    #[abi(c = "struct rte_eth_vmdq_dcb_conf")]
    #[repr(C)]
    pub struct rte_eth_vmdq_dcb_conf {
        /// How many pools.
        pub nb_queue_pools: rte_eth_nb_pools,
        /// Whether unmatched packets go to a default pool.
        pub enable_default_pool: u8,
        /// That pool.
        pub default_pool: u8,
        /// How many of `pool_map` are used.
        pub nb_pool_maps: u8,
        /// Each VLAN's pools.
        pub pool_map: [rte_eth_vmdq_pool_map; 64],
        /// The traffic class of each user priority.
        pub dcb_tc: [u8; 8],
    }

    /// Data-centre bridging on receive.
    #[abi(c = "struct rte_eth_dcb_rx_conf")]
    #[repr(C)]
    pub struct rte_eth_dcb_rx_conf {
        /// How many traffic classes.
        pub nb_tcs: rte_eth_nb_tcs,
        /// The traffic class of each user priority.
        pub dcb_tc: [u8; 8],
    }

    /// Virtual machine device queues on receive.
    #[abi(c = "struct rte_eth_vmdq_rx_conf")]
    #[repr(C)]
    pub struct rte_eth_vmdq_rx_conf {
        /// How many pools.
        pub nb_queue_pools: rte_eth_nb_pools,
        /// Whether unmatched packets go to a default pool.
        pub enable_default_pool: u8,
        /// That pool.
        pub default_pool: u8,
        /// Whether a pool's own packets loop back.
        pub enable_loop_back: u8,
        /// How many of `pool_map` are used.
        pub nb_pool_maps: u8,
        /// Which packets a pool accepts.
        pub rx_mode: u32,
        /// Each VLAN's pools.
        pub pool_map: [rte_eth_vmdq_pool_map; 64],
    }

    /// Virtual machine device queues with data-centre bridging, on transmit.
    #[abi(c = "struct rte_eth_vmdq_dcb_tx_conf")]
    #[repr(C)]
    pub struct rte_eth_vmdq_dcb_tx_conf {
        /// How many pools.
        pub nb_queue_pools: rte_eth_nb_pools,
        /// The traffic class of each user priority.
        pub dcb_tc: [u8; 8],
    }

    /// Data-centre bridging on transmit.
    #[abi(c = "struct rte_eth_dcb_tx_conf")]
    #[repr(C)]
    pub struct rte_eth_dcb_tx_conf {
        /// How many traffic classes.
        pub nb_tcs: rte_eth_nb_tcs,
        /// The traffic class of each user priority.
        pub dcb_tc: [u8; 8],
    }

    /// Virtual machine device queues on transmit.
    #[abi(c = "struct rte_eth_vmdq_tx_conf")]
    #[repr(C)]
    pub struct rte_eth_vmdq_tx_conf {
        /// How many pools.
        pub nb_queue_pools: rte_eth_nb_pools,
    }

    /// Which interrupts a port raises: `lsc`, `rxq` and `rmv`, one bit each from the lowest.
    #[abi(c = "struct rte_eth_intr_conf")]
    #[repr(C)]
    pub struct rte_eth_intr_conf {
        /// The three bits.
        #[abi(bits)]
        pub bits: u32,
    }

    /// A port's advanced receive configuration.
    #[abi(c = "__typeof__(((struct rte_eth_conf *)0)->rx_adv_conf)")]
    #[repr(C)]
    pub struct rte_eth_rx_adv_conf {
        /// Receive-side scaling.
        pub rss_conf: rte_eth_rss_conf,
        /// Virtual machine device queues with data-centre bridging.
        pub vmdq_dcb_conf: rte_eth_vmdq_dcb_conf,
        /// Data-centre bridging.
        pub dcb_rx_conf: rte_eth_dcb_rx_conf,
        /// Virtual machine device queues.
        pub vmdq_rx_conf: rte_eth_vmdq_rx_conf,
    }

    /// A port's advanced transmit configuration: the one its `txmode.mq_mode` names.
    #[abi(c = "__typeof__(((struct rte_eth_conf *)0)->tx_adv_conf)")]
    #[repr(C)]
    pub union rte_eth_tx_adv_conf {
        /// Virtual machine device queues with data-centre bridging.
        pub vmdq_dcb_tx_conf: rte_eth_vmdq_dcb_tx_conf,
        /// Data-centre bridging.
        pub dcb_tx_conf: rte_eth_dcb_tx_conf,
        /// Virtual machine device queues.
        pub vmdq_tx_conf: rte_eth_vmdq_tx_conf,
    }

    /// A port's configuration, as `rte_eth_dev_configure` takes it. All zeros is one queue's
    /// worth of defaults.
    #[abi(c = "struct rte_eth_conf")]
    #[repr(C)]
    pub struct rte_eth_conf {
        /// The link speeds to offer; 0 for all.
        pub link_speeds: u32,
        /// The receive configuration.
        pub rxmode: rte_eth_rxmode,
        /// The transmit configuration.
        pub txmode: rte_eth_txmode,
        /// The loopback mode; 0 for none.
        pub lpbk_mode: u32,
        /// The advanced receive configuration.
        pub rx_adv_conf: rte_eth_rx_adv_conf,
        /// The advanced transmit configuration.
        pub tx_adv_conf: rte_eth_tx_adv_conf,
        /// Which data-centre bridging capabilities to turn on.
        pub dcb_capability_en: u32,
        /// Which interrupts to raise.
        pub intr_conf: rte_eth_intr_conf,
    }

    /// The thresholds of a queue's descriptor ring.
    #[abi(c = "struct rte_eth_thresh")]
    #[repr(C)]
    pub struct rte_eth_thresh {
        /// The prefetch threshold.
        pub pthresh: u8,
        /// The host threshold.
        pub hthresh: u8,
        /// The write-back threshold.
        pub wthresh: u8,
    }

    /// One segment of a split receive buffer.
    #[abi(c = "union rte_eth_rxseg")]
    #[repr(C)]
    pub union rte_eth_rxseg {
        /// The segment: its pool, its length, its offset and its protocol header.
        pub split: rte_eth_rxseg_split,
    }

    /// A split receive buffer's segment.
    #[abi(c = "struct rte_eth_rxseg_split")]
    #[repr(C)]
    pub struct rte_eth_rxseg_split {
        /// The pool the segment's buffers come from.
        pub mp: *mut rte_mempool,
        /// The segment's length.
        pub length: u16,
        /// The data's offset in the buffer.
        pub offset: u16,
        /// The protocol header the segment ends after.
        pub proto_hdr: u32,
    }

    /// A receive queue's configuration; a null pointer asks for the driver's defaults.
    #[abi(c = "struct rte_eth_rxconf")]
    #[repr(C)]
    pub struct rte_eth_rxconf {
        /// The ring's thresholds.
        pub rx_thresh: rte_eth_thresh,
        /// How many descriptors are freed at once.
        pub rx_free_thresh: u16,
        /// Whether packets are dropped when no descriptor is free.
        pub rx_drop_en: u8,
        /// Whether the queue stays stopped when the port starts.
        pub rx_deferred_start: u8,
        /// How many of `rx_seg` are used.
        pub rx_nseg: u16,
        /// The group of a shared receive queue.
        pub share_group: u16,
        /// The queue's number in that group.
        pub share_qid: u16,
        /// The queue's receive offloads.
        pub offloads: u64,
        /// The segments of a split buffer.
        pub rx_seg: *mut rte_eth_rxseg,
        /// The pools of a queue with several.
        pub rx_mempools: *mut *mut rte_mempool,
        /// How many of `rx_mempools` are used.
        pub rx_nmempool: u16,
        /// Reserved.
        pub reserved_64s: [u64; 2],
        /// Reserved.
        pub reserved_ptrs: [*mut c_void; 2],
    }

    /// A transmit queue's configuration; a null pointer asks for the driver's defaults.
    #[abi(c = "struct rte_eth_txconf")]
    #[repr(C)]
    pub struct rte_eth_txconf {
        /// The ring's thresholds.
        pub tx_thresh: rte_eth_thresh,
        /// How many descriptors pass before the driver asks for a status report.
        pub tx_rs_thresh: u16,
        /// Below how many free descriptors the driver frees sent packets.
        pub tx_free_thresh: u16,
        /// Whether the queue stays stopped when the port starts.
        pub tx_deferred_start: u8,
        /// The queue's transmit offloads.
        pub offloads: u64,
        /// Reserved.
        pub reserved_64s: [u64; 2],
        /// Reserved.
        pub reserved_ptrs: [*mut c_void; 2],
    }
}

impl rte_eth_txmode {
    /// The bit of `hw_vlan` that rejects tagged packets.
    pub const HW_VLAN_REJECT_TAGGED: u8 = 1;
    /// The bit of `hw_vlan` that rejects untagged packets.
    pub const HW_VLAN_REJECT_UNTAGGED: u8 = 1 << 1;
    /// The bit of `hw_vlan` that inserts the port's VLAN.
    pub const HW_VLAN_INSERT_PVID: u8 = 1 << 2;
}

impl rte_eth_intr_conf {
    /// The bit that asks for link status interrupts.
    pub const LSC: u32 = 1;
    /// The bit that asks for receive queue interrupts.
    pub const RXQ: u32 = 1 << 1;
    /// The bit that asks for device removal interrupts.
    pub const RMV: u32 = 1 << 2;
}
