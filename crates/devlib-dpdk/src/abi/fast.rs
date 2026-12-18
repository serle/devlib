// SPDX-License-Identifier: BSD-3-Clause
// Transcribed from DPDK's `rte_ethdev_core.h` and `rte_mempool.h`:
// Copyright(c) 2017 Intel Corporation
// Copyright(c) 2010-2014 Intel Corporation.
// Copyright(c) 2016 6WIND S.A.
// Copyright(c) 2022 SmartShare Systems

//! What the bursts and the allocation read: the per-port table of burst functions, and a pool
//! with its per-lcore caches and its driver's functions.

use core::ffi::{c_char, c_int, c_uint, c_void};

use super::mbuf::rte_mbuf;
use super::port::rte_iova_t;

/// The most objects a pool's per-lcore cache is sized for (`RTE_MEMPOOL_CACHE_MAX_SIZE`).
pub const RTE_MEMPOOL_CACHE_MAX_SIZE: u32 = 512;

/// The room left before a packet's data when it is reset (`RTE_PKTMBUF_HEADROOM`).
pub const RTE_PKTMBUF_HEADROOM: u16 = 128;

/// The lcore number of a thread DPDK does not know (`LCORE_ID_ANY`).
pub const LCORE_ID_ANY: c_uint = c_uint::MAX;

devlib::abi! {
    /// A driver's receive function: the queue's own data, where to put packets, and how many at
    /// most. It answers how many it put.
    pub type eth_rx_burst_t =
        unsafe extern "C" fn(rxq: *mut c_void, rx_pkts: *mut *mut rte_mbuf, nb_pkts: u16) -> u16;

    /// A driver's send function: the queue's own data, the packets, and how many. It answers how
    /// many it took, from the front.
    pub type eth_tx_burst_t =
        unsafe extern "C" fn(txq: *mut c_void, tx_pkts: *mut *mut rte_mbuf, nb_pkts: u16) -> u16;

    /// A pool driver's dequeue: `n` objects into `obj_table`, all or none. 0, or a negated errno.
    pub type rte_mempool_dequeue_t =
        unsafe extern "C" fn(mp: *mut rte_mempool, obj_table: *mut *mut c_void, n: c_uint) -> c_int;

    /// One direction's queues of a port: each queue's own data, and each queue's callbacks.
    #[abi(c = "struct rte_ethdev_qdata")]
    #[repr(C)]
    pub struct rte_ethdev_qdata {
        /// The queues' own data, by queue number.
        pub data: *mut *mut c_void,
        /// The queues' callback lists, by queue number; each is written atomically while
        /// bursts run.
        pub clbk: *mut *mut c_void,
    }

    /// One port's row of `rte_eth_fp_ops`: the driver's burst functions and its queues.
    #[abi(c = "struct rte_eth_fp_ops")]
    #[repr(C, align(64))]
    pub struct rte_eth_fp_ops {
        /// The receive queues.
        pub rxq: rte_ethdev_qdata,
        /// The driver's receive function; a function that answers 0 while the port is stopped.
        pub rx_pkt_burst: Option<eth_rx_burst_t>,
        /// The driver's count of used receive descriptors.
        pub rx_queue_count: *mut c_void,
        /// The driver's check of one receive descriptor.
        pub rx_descriptor_status: *mut c_void,
        /// The driver's refill of receive descriptors with recycled packets.
        pub recycle_rx_descriptors_refill: *mut c_void,
        /// Reserved.
        pub reserved1: [usize; 2],
        /// The transmit queues.
        pub txq: rte_ethdev_qdata,
        /// The driver's send function; a function that answers 0 while the port is stopped.
        pub tx_pkt_burst: Option<eth_tx_burst_t>,
        /// The driver's preparation of packets for sending.
        pub tx_pkt_prepare: *mut c_void,
        /// The driver's check of one transmit descriptor.
        pub tx_descriptor_status: *mut c_void,
        /// The driver's reuse of sent packets.
        pub recycle_tx_mbufs_reuse: *mut c_void,
        /// The driver's count of used transmit descriptors.
        pub tx_queue_count: *mut c_void,
        /// Reserved.
        pub reserved2: [usize; 1],
    }

    /// A pool: a fixed number of objects made in advance, with a cache per lcore in front.
    #[abi(c = "struct rte_mempool")]
    #[repr(C, align(64))]
    pub struct rte_mempool {
        /// The pool's name.
        pub name: [c_char; 26],
        /// The driver's own data: a ring, as a rule.
        pub pool_data: *mut c_void,
        /// The driver's configuration.
        pub pool_config: *mut c_void,
        /// The memory zone the pool's header is in.
        pub mz: *const c_void,
        /// The pool's flags.
        pub flags: c_uint,
        /// The NUMA node the pool was asked for on.
        pub socket_id: c_int,
        /// How many objects the pool can hold.
        pub size: u32,
        /// How many objects one lcore's cache holds; 0 for a pool with no cache.
        pub cache_size: u32,
        /// The size of one object.
        pub elt_size: u32,
        /// The size of the header before each object.
        pub header_size: u32,
        /// The size of the trailer after each object.
        pub trailer_size: u32,
        /// The size of the private data after the pool's header.
        pub private_data_size: c_uint,
        /// Which row of `rte_mempool_ops_table` holds the pool's driver.
        pub ops_index: i32,
        /// The per-lcore caches, by lcore number.
        pub local_cache: *mut rte_mempool_cache,
        /// How many objects the pool holds now that it is populated.
        pub populated_size: u32,
        /// The list of the pool's objects.
        pub elt_list: [*mut c_void; 2],
        /// How many memory chunks the pool is made of.
        pub nb_mem_chunks: u32,
        /// The list of the pool's memory chunks.
        pub mem_list: [*mut c_void; 2],
    }

    /// One lcore's cache of a pool: a stack of free objects that only that lcore touches.
    #[abi(c = "struct rte_mempool_cache")]
    #[repr(C, align(64))]
    pub struct rte_mempool_cache {
        /// How many objects the cache is refilled to.
        pub size: u32,
        /// Above how many the cache is flushed back to the pool.
        pub flushthresh: u32,
        /// How many objects the cache holds now.
        pub len: u32,
        /// The rest of the first cache line: C aligns `objs` to the next.
        #[abi(padding)]
        pub reserved: [u32; 13],
        /// The objects, the hottest last: room for twice the largest cache.
        pub objs: [*mut c_void; 1024],
    }

    /// A pool driver: its name and its functions.
    #[abi(c = "struct rte_mempool_ops")]
    #[repr(C, align(64))]
    pub struct rte_mempool_ops {
        /// The driver's name.
        pub name: [c_char; 32],
        /// Makes the driver's own data for a pool.
        pub alloc: *mut c_void,
        /// Frees it.
        pub free: *mut c_void,
        /// Puts objects back.
        pub enqueue: *mut c_void,
        /// Takes objects: all or none.
        pub dequeue: Option<rte_mempool_dequeue_t>,
        /// Counts the objects available.
        pub get_count: *mut c_void,
        /// Says how much memory a number of objects needs.
        pub calc_mem_size: *mut c_void,
        /// Fills the pool with objects.
        pub populate: *mut c_void,
        /// Describes the pool.
        pub get_info: *mut c_void,
        /// Takes blocks of adjacent objects.
        pub dequeue_contig_blocks: *mut c_void,
    }

    /// Every registered pool driver: what a pool's `ops_index` counts into.
    #[abi(c = "struct rte_mempool_ops_table")]
    #[repr(C, align(64))]
    pub struct rte_mempool_ops_table {
        /// The lock taken while a driver registers.
        pub sl: c_int,
        /// How many drivers are registered.
        pub num_ops: u32,
        /// The drivers.
        pub ops: [rte_mempool_ops; 16],
    }

    /// What `rte_mempool_mem_iter` runs for each memory chunk of a pool, on the caller's
    /// thread, inside the call.
    pub type rte_mempool_mem_cb_t = unsafe extern "C" fn(
        mp: *mut rte_mempool,
        opaque: *mut c_void,
        memhdr: *mut rte_mempool_memhdr,
        mem_idx: c_uint,
    );

    /// One memory chunk of a pool: virtually and physically contiguous.
    #[abi(c = "struct rte_mempool_memhdr")]
    #[repr(C)]
    pub struct rte_mempool_memhdr {
        /// The next chunk of the pool's list.
        pub next: *mut rte_mempool_memhdr,
        /// The pool.
        pub mp: *mut rte_mempool,
        /// Where the chunk starts.
        pub addr: *mut c_void,
        /// Its address as a device sees it.
        pub iova: rte_iova_t,
        /// Its length in bytes.
        pub len: usize,
        /// The function that frees it (`rte_mempool_memchunk_free_cb_t`), not called here.
        pub free_cb: *mut c_void,
        /// Its argument.
        pub opaque: *mut c_void,
    }

    /// One area of memory DPDK did not allocate, given to `rte_pktmbuf_pool_create_extbuf` for
    /// its packets' data.
    #[abi(c = "struct rte_pktmbuf_extmem")]
    #[repr(C)]
    pub struct rte_pktmbuf_extmem {
        /// Where the area starts.
        pub buf_ptr: *mut c_void,
        /// Its address as a device sees it.
        pub buf_iova: rte_iova_t,
        /// Its length in bytes.
        pub buf_len: usize,
        /// The size of one packet's data in it.
        pub elt_size: u16,
    }
}
