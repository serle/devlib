// SPDX-License-Identifier: BSD-3-Clause
// Transcribed from DPDK's `rte_ethdev.h`, `rte_ether.h`, `rte_eal.h`, `rte_launch.h`,
// `rte_epoll.h` and `rte_dev.h`:
// Copyright(c) 2010-2017 Intel Corporation
// Copyright(c) 2010-2018 Intel Corporation
// Copyright(c) 2010-2014 Intel Corporation
// Copyright(C) 2021 Marvell International Ltd.
// Copyright(c) 2014 6WIND S.A.

//! The environment's types, and what a port answers about itself.

use core::ffi::{c_char, c_int, c_uint, c_void};

use super::conf::{rte_eth_err_handle_mode, rte_eth_rxconf, rte_eth_txconf};
use super::mbuf::rte_mbuf;

/// A physical address.
pub type phys_addr_t = u64;

/// An address as a device sees it: physical, or the process's own, by the EAL's mode.
pub type rte_iova_t = u64;

devlib::abi! {
    /// What `rte_eal_remote_launch` runs on a worker: its answer is `rte_eal_wait_lcore`'s.
    pub type lcore_function_t = unsafe extern "C" fn(arg: *mut c_void) -> c_int;

    /// What an epoll event of DPDK's runs: the descriptor, and the word it was registered with.
    pub type rte_intr_event_cb_t = unsafe extern "C" fn(fd: c_int, arg: *mut c_void);

    /// A receive callback: it gets each burst's packets after the driver and answers how many are
    /// left, having freed or kept the others.
    pub type rte_rx_callback_fn = unsafe extern "C" fn(
        port_id: u16,
        queue: u16,
        pkts: *mut *mut rte_mbuf,
        nb_pkts: u16,
        max_pkts: u16,
        user_param: *mut c_void,
    ) -> u16;

    /// A transmit callback: it gets each burst's packets before the driver and answers how many to
    /// send.
    pub type rte_tx_callback_fn = unsafe extern "C" fn(
        port_id: u16,
        queue: u16,
        pkts: *mut *mut rte_mbuf,
        nb_pkts: u16,
        user_param: *mut c_void,
    ) -> u16;

    /// A device as a bus knows it: what `rte_eth_dev_info_get` answers, and a device mapping is
    /// made on.
    #[abi(c = "struct rte_device", opaque)]
    pub struct rte_device;

    /// A registered receive or transmit callback.
    #[abi(c = "struct rte_eth_rxtx_callback", opaque)]
    pub struct rte_eth_rxtx_callback;

    /// What kind of process this is to DPDK.
    #[abi(c = "enum rte_proc_type_t", prefix = "RTE_PROC_")]
    #[repr(transparent)]
    pub struct rte_proc_type_t(pub c_int);

    impl rte_proc_type_t {
        /// Let DPDK find out.
        pub const AUTO: Self = Self(-1);
        /// The process that owns the memory.
        pub const PRIMARY: Self = Self(0);
        /// A process attached to a primary's memory.
        pub const SECONDARY: Self = Self(1);
        /// Not a valid answer.
        pub const INVALID: Self = Self(2);
    }

    /// How addresses are given to devices.
    #[abi(c = "enum rte_iova_mode", prefix = "RTE_IOVA_")]
    #[repr(transparent)]
    pub struct rte_iova_mode(pub c_uint);

    impl rte_iova_mode {
        /// No preference; also what is answered before the EAL starts.
        pub const DC: Self = Self(0);
        /// Physical addresses.
        pub const PA: Self = Self(1);
        /// The process's own addresses.
        pub const VA: Self = Self(2);
    }

    /// The system's `struct timespec`, as the timesync calls take it.
    #[abi(c = "struct timespec")]
    #[repr(C)]
    pub struct timespec {
        /// Seconds.
        pub tv_sec: i64,
        /// Nanoseconds.
        pub tv_nsec: i64,
    }

    /// What an epoll event of DPDK's carries.
    #[abi(c = "struct rte_epoll_data")]
    #[repr(C)]
    pub struct rte_epoll_data {
        /// The events asked for.
        pub event: u32,
        /// The caller's word.
        pub data: *mut c_void,
        /// What runs when the event fires.
        pub cb_fun: Option<rte_intr_event_cb_t>,
        /// The word that function is given.
        pub cb_arg: *mut c_void,
    }

    /// One event `rte_epoll_wait` answers.
    #[abi(c = "struct rte_epoll_event")]
    #[repr(C)]
    pub struct rte_epoll_event {
        /// Whether the event is valid, and being run.
        pub status: u32,
        /// The descriptor the event is on.
        pub fd: c_int,
        /// The epoll instance it is registered in.
        pub epfd: c_int,
        /// What it carries.
        pub epdata: rte_epoll_data,
    }

    /// An Ethernet address.
    #[abi(c = "struct rte_ether_addr")]
    #[repr(C, align(2))]
    pub struct rte_ether_addr {
        /// The six bytes, in the order they are sent.
        pub addr_bytes: [u8; 6],
    }

    /// The limits of a descriptor ring.
    #[abi(c = "struct rte_eth_desc_lim")]
    #[repr(C)]
    pub struct rte_eth_desc_lim {
        /// The most descriptors.
        pub nb_max: u16,
        /// The fewest.
        pub nb_min: u16,
        /// What their number must be a multiple of.
        pub nb_align: u16,
        /// The most segments of one packet with segmentation offload.
        pub nb_seg_max: u16,
        /// The most segments of one packet without it.
        pub nb_mtu_seg_max: u16,
    }

    /// What a port's buffer split can do.
    #[abi(c = "struct rte_eth_rxseg_capa")]
    #[repr(C, align(4))]
    pub struct rte_eth_rxseg_capa {
        /// `multi_pools` and `offset_allowed`, one bit each from the lowest, then
        /// `offset_align_log2` in four bits.
        #[abi(bits)]
        pub bits: u8,
        /// The most segments.
        pub max_nseg: u16,
        /// Reserved.
        pub reserved: u16,
    }

    /// The driver's preferred queue sizes.
    #[abi(c = "struct rte_eth_dev_portconf")]
    #[repr(C)]
    pub struct rte_eth_dev_portconf {
        /// The burst size.
        pub burst_size: u16,
        /// The ring size.
        pub ring_size: u16,
        /// The number of queues.
        pub nb_queues: u16,
    }

    /// Where a port sits in an embedded switch.
    #[abi(c = "struct rte_eth_switch_info")]
    #[repr(C)]
    pub struct rte_eth_switch_info {
        /// The switch's name.
        pub name: *const c_char,
        /// The switch's domain.
        pub domain_id: u16,
        /// The port's number on the switch.
        pub port_id: u16,
        /// The receive domain shared queues are grouped by.
        pub rx_domain: u16,
    }

    /// What a port says of itself: `rte_eth_dev_info_get`'s answer.
    #[abi(c = "struct rte_eth_dev_info")]
    #[repr(C)]
    pub struct rte_eth_dev_info {
        /// The device behind the port: what a device mapping is made on.
        pub device: *mut rte_device,
        /// The driver's name.
        pub driver_name: *const c_char,
        /// The kernel's interface index, or 0.
        pub if_index: c_uint,
        /// The smallest MTU.
        pub min_mtu: u16,
        /// The largest MTU.
        pub max_mtu: u16,
        /// The device's flags.
        pub dev_flags: *const u32,
        /// The smallest receive buffer.
        pub min_rx_bufsize: u32,
        /// The largest receive buffer; `u32::MAX` for no limit.
        pub max_rx_bufsize: u32,
        /// The largest packet received.
        pub max_rx_pktlen: u32,
        /// The largest packet large-receive offload builds.
        pub max_lro_pkt_size: u32,
        /// The most receive queues.
        pub max_rx_queues: u16,
        /// The most transmit queues.
        pub max_tx_queues: u16,
        /// The most Ethernet addresses.
        pub max_mac_addrs: u32,
        /// The most hashed Ethernet addresses.
        pub max_hash_mac_addrs: u32,
        /// The most virtual functions.
        pub max_vfs: u16,
        /// The most virtual machine device queue pools.
        pub max_vmdq_pools: u16,
        /// What buffer split can do.
        pub rx_seg_capa: rte_eth_rxseg_capa,
        /// Every receive offload, per port or per queue.
        pub rx_offload_capa: u64,
        /// Every transmit offload.
        pub tx_offload_capa: u64,
        /// The receive offloads a single queue can have.
        pub rx_queue_offload_capa: u64,
        /// The transmit offloads a single queue can have.
        pub tx_queue_offload_capa: u64,
        /// The size of the receive-side scaling table.
        pub reta_size: u16,
        /// The size of its key in bytes.
        pub hash_key_size: u8,
        /// Which hash functions it has.
        pub rss_algo_capa: u32,
        /// Which headers it can hash.
        pub flow_type_rss_offloads: u64,
        /// The driver's default receive queue configuration.
        pub default_rxconf: rte_eth_rxconf,
        /// The driver's default transmit queue configuration.
        pub default_txconf: rte_eth_txconf,
        /// The first virtual machine device queue.
        pub vmdq_queue_base: u16,
        /// How many there are.
        pub vmdq_queue_num: u16,
        /// The first virtual machine device queue pool.
        pub vmdq_pool_base: u16,
        /// The limits of a receive ring.
        pub rx_desc_lim: rte_eth_desc_lim,
        /// The limits of a transmit ring.
        pub tx_desc_lim: rte_eth_desc_lim,
        /// The link speeds the port can do.
        pub speed_capa: u32,
        /// How many receive queues are configured.
        pub nb_rx_queues: u16,
        /// How many transmit queues are configured.
        pub nb_tx_queues: u16,
        /// The most pools one receive queue takes.
        pub max_rx_mempools: u16,
        /// The driver's preferred receive sizes.
        pub default_rxportconf: rte_eth_dev_portconf,
        /// The driver's preferred transmit sizes.
        pub default_txportconf: rte_eth_dev_portconf,
        /// What the device can do beyond offloads.
        pub dev_capa: u64,
        /// Where the port sits in a switch.
        pub switch_info: rte_eth_switch_info,
        /// How the port handles an error of its own.
        pub err_handle_mode: rte_eth_err_handle_mode,
        /// Reserved.
        pub reserved_64s: [u64; 2],
        /// Reserved.
        pub reserved_ptrs: [*mut c_void; 2],
    }

    /// A port's link: its speed, then one bit each for duplex, autonegotiation and status and
    /// six for the connector, all in one 64-bit word that is read and written atomically.
    #[abi(c = "struct rte_eth_link")]
    #[repr(C)]
    pub struct rte_eth_link {
        /// The whole word.
        pub val64: u64,
    }

    /// A port's counters.
    #[abi(c = "struct rte_eth_stats")]
    #[repr(C)]
    pub struct rte_eth_stats {
        /// Packets received.
        pub ipackets: u64,
        /// Packets sent.
        pub opackets: u64,
        /// Bytes received.
        pub ibytes: u64,
        /// Bytes sent.
        pub obytes: u64,
        /// Packets the device dropped for want of room.
        pub imissed: u64,
        /// Packets received in error.
        pub ierrors: u64,
        /// Packets that failed to send.
        pub oerrors: u64,
        /// Receives that found no free packet in the pool.
        pub rx_nombuf: u64,
    }

    /// 64 entries of the receive-side scaling table: which to touch, and their queues.
    #[abi(c = "struct rte_eth_rss_reta_entry64")]
    #[repr(C)]
    pub struct rte_eth_rss_reta_entry64 {
        /// One bit per entry to read or write.
        pub mask: u64,
        /// The queue of each entry.
        pub reta: [u16; 64],
    }
}

impl rte_eth_link {
    /// The speed in megabits per second; 0 for none, `u32::MAX` for unknown.
    #[must_use]
    pub const fn link_speed(&self) -> u32 {
        // The low half of the word, by C's layout on a little-endian target.
        (self.val64 & 0xffff_ffff) as u32
    }

    /// Whether the link is full duplex.
    #[must_use]
    pub const fn link_duplex(&self) -> bool {
        self.val64 >> 32 & 1 != 0
    }

    /// Whether the speed was autonegotiated.
    #[must_use]
    pub const fn link_autoneg(&self) -> bool {
        self.val64 >> 33 & 1 != 0
    }

    /// Whether the link is up.
    #[must_use]
    pub const fn link_status(&self) -> bool {
        self.val64 >> 34 & 1 != 0
    }

    /// The connector's kind.
    #[must_use]
    pub const fn link_connector(&self) -> u8 {
        (self.val64 >> 35 & 0x3f) as u8
    }
}

impl rte_eth_rxseg_capa {
    /// Whether each segment may come from its own pool.
    #[must_use]
    pub const fn multi_pools(&self) -> bool {
        self.bits & 1 != 0
    }

    /// Whether a segment's data may start at an offset.
    #[must_use]
    pub const fn offset_allowed(&self) -> bool {
        self.bits >> 1 & 1 != 0
    }

    /// The base-2 logarithm of the alignment such an offset needs.
    #[must_use]
    pub const fn offset_align_log2(&self) -> u8 {
        self.bits >> 2 & 0xf
    }
}
