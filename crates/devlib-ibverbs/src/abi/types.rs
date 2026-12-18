// SPDX-License-Identifier: Linux-OpenIB
// The types here are transcribed from rdma-core's `infiniband/verbs.h`:
// Copyright (c) 2004, 2005 Topspin Communications.  All rights reserved.
// Copyright (c) 2004, 2011-2012 Intel Corporation.  All rights reserved.
// Copyright (c) 2005, 2006, 2007 Cisco Systems, Inc.  All rights reserved.
// Copyright (c) 2005 PathScale, Inc.  All rights reserved.
// Copyright (c) 2020 Intel Corporation.  All rights reserved.

//! The types themselves, in the header's order.

use core::ffi::{c_char, c_int, c_uint, c_void};

use super::ibv_context;

/// A 64-bit number in network byte order, as the kernel's headers name it.
pub type __be64 = u64;

/// A 16-bit number in network byte order, as the kernel's headers name it.
pub type __be16 = u16;

devlib::abi! {
    /// An RDMA device, as `ibv_get_device_list` lists it.
    #[abi(c = "struct ibv_device", opaque)]
    pub struct ibv_device;

    /// A protection domain: what a memory region and a queue pair are created in.
    #[abi(c = "struct ibv_pd")]
    #[repr(C)]
    pub struct ibv_pd {
        /// The device the domain is on.
        pub context: *mut ibv_context,
        /// The kernel's handle.
        pub handle: u32,
    }

    /// A registered memory region.
    #[abi(c = "struct ibv_mr")]
    #[repr(C)]
    pub struct ibv_mr {
        /// The device the region is registered on.
        pub context: *mut ibv_context,
        /// The domain it is registered in.
        pub pd: *mut ibv_pd,
        /// Where the region starts.
        pub addr: *mut c_void,
        /// Its length in bytes.
        pub length: usize,
        /// The kernel's handle.
        pub handle: u32,
        /// The key a local work request names the region by.
        pub lkey: u32,
        /// The key a remote peer names the region by.
        pub rkey: u32,
    }

    /// Which kind of memory window: type 1 is bound by a call, type 2 by a work request on a
    /// queue pair, which also names its key.
    #[abi(c = "enum ibv_mw_type", prefix = "IBV_MW_")]
    #[repr(transparent)]
    pub struct ibv_mw_type(pub c_uint);

    impl ibv_mw_type {
        /// Bound by a call, `ibv_bind_mw`: not offered by this crate.
        pub const TYPE_1: Self = Self(1);
        /// Bound by a work request (`IBV_WR_BIND_MW`) on one queue pair.
        pub const TYPE_2: Self = Self(2);
    }

    /// A memory window: a key a peer names a range of a registered region by, bound and
    /// invalidated by work requests, apart from the registration.
    #[abi(c = "struct ibv_mw")]
    #[repr(C)]
    pub struct ibv_mw {
        /// The device the window is on.
        pub context: *mut ibv_context,
        /// The domain it was allocated in.
        pub pd: *mut ibv_pd,
        /// The key as allocated; a bind names the key it gives the window.
        pub rkey: u32,
        /// The kernel's handle.
        pub handle: u32,
        /// Which kind.
        pub r#type: ibv_mw_type,
    }

    /// What an allocation of the device's own memory asks for.
    #[abi(c = "struct ibv_alloc_dm_attr")]
    #[repr(C)]
    pub struct ibv_alloc_dm_attr {
        /// How many bytes; at most the device's `max_dm_size`.
        pub length: usize,
        /// The alignment asked for, as a power of two; 0 for the provider's own.
        pub log_align_req: u32,
        /// Which further fields are set: 0.
        pub comp_mask: u32,
    }

    /// Memory on the device itself (a ConnectX's MEMIC), allocated with `alloc_dm`: reached
    /// from the host only through the two copy functions it holds, and by the device through
    /// a registration over it.
    #[abi(c = "struct ibv_dm")]
    #[repr(C)]
    pub struct ibv_dm {
        /// The device the memory is on.
        pub context: *mut ibv_context,
        /// Copies host bytes into the memory: the header's `ibv_memcpy_to_dm`.
        pub memcpy_to_dm:
            Option<unsafe extern "C" fn(*mut ibv_dm, u64, *const c_void, usize) -> c_int>,
        /// Copies bytes of the memory to the host: the header's `ibv_memcpy_from_dm`.
        pub memcpy_from_dm:
            Option<unsafe extern "C" fn(*mut c_void, *mut ibv_dm, u64, usize) -> c_int>,
        /// Which further fields are set.
        pub comp_mask: u32,
        /// The kernel's handle.
        pub handle: u32,
    }

    /// What a window is bound to: a range of a region, and what a peer may do with it.
    #[abi(c = "struct ibv_mw_bind_info")]
    #[repr(C)]
    pub struct ibv_mw_bind_info {
        /// The region the range is in, registered with `MW_BIND`.
        pub mr: *mut ibv_mr,
        /// Where the range starts, as the region is addressed.
        pub addr: u64,
        /// Its length in bytes; 0 makes the window name nothing.
        pub length: u64,
        /// What a peer may do: [`ibv_access_flags`], the remote ones.
        pub mw_access_flags: c_uint,
    }

    /// What a memory registration permits.
    #[abi(c = "enum ibv_access_flags", flags, prefix = "IBV_ACCESS_")]
    #[repr(transparent)]
    pub struct ibv_access_flags(pub c_uint);

    impl ibv_access_flags {
        /// The local side may write.
        pub const LOCAL_WRITE: Self = Self(1);
        /// A remote peer may write.
        pub const REMOTE_WRITE: Self = Self(1 << 1);
        /// A remote peer may read.
        pub const REMOTE_READ: Self = Self(1 << 2);
        /// A remote peer may run atomic operations.
        pub const REMOTE_ATOMIC: Self = Self(1 << 3);
        /// A memory window may be bound to the region.
        pub const MW_BIND: Self = Self(1 << 4);
        /// The region's addresses start at zero.
        pub const ZERO_BASED: Self = Self(1 << 5);
        /// Pages are pinned on demand.
        pub const ON_DEMAND: Self = Self(1 << 6);
        /// The region is backed by huge pages.
        pub const HUGETLB: Self = Self(1 << 7);
        /// A remote peer may flush the region globally.
        pub const FLUSH_GLOBAL: Self = Self(1 << 8);
        /// A remote peer may flush the region to persistence.
        pub const FLUSH_PERSISTENT: Self = Self(1 << 9);
        /// The device may reorder accesses to the region.
        pub const RELAXED_ORDERING: Self = Self(1 << 20);
    }

    /// Which atomic operations a device supports.
    #[abi(c = "enum ibv_atomic_cap", prefix = "IBV_ATOMIC_")]
    #[repr(transparent)]
    pub struct ibv_atomic_cap(pub c_uint);

    impl ibv_atomic_cap {
        /// None.
        pub const NONE: Self = Self(0);
        /// Atomic among the queue pairs of this device.
        pub const HCA: Self = Self(1);
        /// Atomic among every operation on the memory.
        pub const GLOB: Self = Self(2);
    }

    /// What a device can do, as `ibv_query_device` answers.
    #[abi(c = "struct ibv_device_attr")]
    #[repr(C)]
    pub struct ibv_device_attr {
        /// The firmware's version, a C string.
        pub fw_ver: [c_char; 64],
        /// The node's GUID, big-endian.
        pub node_guid: u64,
        /// The system image's GUID, big-endian.
        pub sys_image_guid: u64,
        /// The largest region that can be registered, in bytes.
        pub max_mr_size: u64,
        /// The page sizes the device supports, one bit each.
        pub page_size_cap: u64,
        /// The vendor, by IEEE number.
        pub vendor_id: u32,
        /// The vendor's part number.
        pub vendor_part_id: u32,
        /// The hardware's version.
        pub hw_ver: u32,
        /// The most queue pairs.
        pub max_qp: c_int,
        /// The most work requests outstanding on a queue.
        pub max_qp_wr: c_int,
        /// The device's capabilities, one bit each.
        pub device_cap_flags: c_uint,
        /// The most scatter-gather entries of a work request.
        pub max_sge: c_int,
        /// The most scatter-gather entries of an RDMA read.
        pub max_sge_rd: c_int,
        /// The most completion queues.
        pub max_cq: c_int,
        /// The most entries of a completion queue.
        pub max_cqe: c_int,
        /// The most memory regions.
        pub max_mr: c_int,
        /// The most protection domains.
        pub max_pd: c_int,
        /// The most RDMA reads and atomics outstanding per queue pair, as target.
        pub max_qp_rd_atom: c_int,
        /// The same per end-to-end context.
        pub max_ee_rd_atom: c_int,
        /// The most resources for incoming RDMA reads and atomics.
        pub max_res_rd_atom: c_int,
        /// The most RDMA reads and atomics outstanding per queue pair, as initiator.
        pub max_qp_init_rd_atom: c_int,
        /// The same per end-to-end context.
        pub max_ee_init_rd_atom: c_int,
        /// Which atomic operations are supported.
        pub atomic_cap: ibv_atomic_cap,
        /// The most end-to-end contexts.
        pub max_ee: c_int,
        /// The most reliable-datagram domains.
        pub max_rdd: c_int,
        /// The most memory windows.
        pub max_mw: c_int,
        /// The most raw IPv6 queue pairs.
        pub max_raw_ipv6_qp: c_int,
        /// The most raw Ethertype queue pairs.
        pub max_raw_ethy_qp: c_int,
        /// The most multicast groups.
        pub max_mcast_grp: c_int,
        /// The most queue pairs attached to one multicast group.
        pub max_mcast_qp_attach: c_int,
        /// The most queue pairs attached to multicast groups in all.
        pub max_total_mcast_qp_attach: c_int,
        /// The most address handles.
        pub max_ah: c_int,
        /// The most fast memory regions.
        pub max_fmr: c_int,
        /// The most mappings of one fast memory region.
        pub max_map_per_fmr: c_int,
        /// The most shared receive queues.
        pub max_srq: c_int,
        /// The most work requests outstanding on a shared receive queue.
        pub max_srq_wr: c_int,
        /// The most scatter-gather entries of a shared receive queue's request.
        pub max_srq_sge: c_int,
        /// The most partition keys.
        pub max_pkeys: u16,
        /// The local acknowledgement delay.
        pub local_ca_ack_delay: u8,
        /// How many physical ports the device has.
        pub phys_port_cnt: u8,
    }

    /// The two halves of a GID, both big-endian.
    #[abi(c = "__typeof__(((union ibv_gid *)0)->global)")]
    #[repr(C)]
    pub struct ibv_gid_global {
        /// The subnet's prefix.
        pub subnet_prefix: u64,
        /// The interface's identifier.
        pub interface_id: u64,
    }

    /// A port's address: 16 bytes, read whole or as two halves.
    #[abi(c = "union ibv_gid")]
    #[repr(C)]
    pub union ibv_gid {
        /// The 16 bytes.
        pub raw: [u8; 16],
        /// The two halves.
        pub global: ibv_gid_global,
    }
}
