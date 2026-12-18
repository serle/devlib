// SPDX-License-Identifier: BSD-3-Clause
// Transcribed from DPDK's `rte_mbuf_core.h`, `rte_mbuf.h` and `rte_mbuf_dyn.h`:
// Copyright(c) 2010-2014 Intel Corporation.
// Copyright 2014 6WIND S.A.
// Copyright 2019 6WIND S.A.

//! A packet's header, `rte_mbuf`, and what goes with it: an attached buffer's shared record,
//! and the names by which a dynamic field or flag is registered.

use core::ffi::{CStr, c_char, c_uint, c_void};

use super::fast::rte_mempool;
use super::port::rte_iova_t;

/// The flag of a packet whose data is an attached buffer (`RTE_MBUF_F_EXTERNAL`).
pub const RTE_MBUF_F_EXTERNAL: u64 = 1 << 61;

/// The port number of a packet that came from no port (`RTE_MBUF_PORT_INVALID`).
pub const RTE_MBUF_PORT_INVALID: u16 = u16::MAX;

devlib::abi! {
    /// What runs when the last reference to an attached buffer goes: the buffer's address, and the
    /// word the buffer was attached with.
    pub type rte_mbuf_extbuf_free_callback_t =
        unsafe extern "C" fn(addr: *mut c_void, opaque: *mut c_void);

    /// A packet's header: 128 bytes that describe one packet, followed as a rule by its bytes.
    /// Whoever holds the pointer owns the packet.
    ///
    /// The layout is that of a DPDK built with `RTE_IOVA_IN_MBUF` set, the default.
    #[abi(c = "struct rte_mbuf")]
    #[repr(C, align(64))]
    pub struct rte_mbuf {
        /// Where the packet's buffer starts.
        pub buf_addr: *mut c_void,
        /// The buffer's address as a device sees it.
        pub buf_iova: rte_iova_t,
        /// How far into the buffer the data starts.
        pub data_off: u16,
        /// How many references the packet has.
        pub refcnt: u16,
        /// How many segments the packet is made of.
        pub nb_segs: u16,
        /// The port the packet came in on; 65,535 for none.
        pub port: u16,
        /// The offload flags, a dynamic flag among them.
        pub ol_flags: u64,
        /// What the packet's headers are, layer by layer.
        pub packet_type: u32,
        /// The length of the whole packet, over all its segments.
        pub pkt_len: u32,
        /// The length of the data in this segment.
        pub data_len: u16,
        /// The VLAN tag, in the CPU's byte order.
        pub vlan_tci: u16,
        /// The receive hash, or what a scheduler keeps in its place.
        pub hash: rte_mbuf_hash,
        /// The outer VLAN tag.
        pub vlan_tci_outer: u16,
        /// The length of the buffer.
        pub buf_len: u16,
        /// The pool the packet came from, and goes back to.
        pub pool: *mut rte_mempool,
        /// The next segment; null for the last. The second cache line starts here.
        pub next: *mut rte_mbuf,
        /// The header lengths a transmit offload needs, packed.
        pub tx_offload: u64,
        /// The shared record of an attached buffer.
        pub shinfo: *mut rte_mbuf_ext_shared_info,
        /// The size of the application's private area after the header.
        pub priv_size: u16,
        /// The timesync flags of a received packet.
        pub timesync: u16,
        /// The room dynamic fields are registered in.
        pub dynfield1: [u32; 9],
    }

    /// The eight bytes of a packet that hold its receive hash.
    #[abi(c = "__typeof__(((struct rte_mbuf *)0)->hash)")]
    #[repr(C)]
    pub union rte_mbuf_hash {
        /// The receive-side scaling hash.
        pub rss: u32,
        /// A scheduler's queue, class and colour.
        pub sched: rte_mbuf_sched,
        /// A value of the application's own.
        pub usr: u32,
    }

    /// What a scheduler keeps in a packet.
    #[abi(c = "struct rte_mbuf_sched")]
    #[repr(C)]
    pub struct rte_mbuf_sched {
        /// The queue.
        pub queue_id: u32,
        /// The traffic class.
        pub traffic_class: u8,
        /// The colour.
        pub color: u8,
        /// Reserved.
        pub reserved: u16,
    }

    /// The record every packet attached to one external buffer shares.
    #[abi(c = "struct rte_mbuf_ext_shared_info")]
    #[repr(C)]
    pub struct rte_mbuf_ext_shared_info {
        /// What runs when the last reference goes.
        pub free_cb: Option<rte_mbuf_extbuf_free_callback_t>,
        /// The word that callback is given.
        pub fcb_opaque: *mut c_void,
        /// How many packets hold the buffer.
        pub refcnt: u16,
    }

    /// A dynamic field to register: its name, and the bytes it needs.
    #[abi(c = "struct rte_mbuf_dynfield")]
    #[repr(C)]
    pub struct rte_mbuf_dynfield {
        /// The field's name, ended by a zero byte.
        pub name: [c_char; 64],
        /// Its size in bytes.
        pub size: usize,
        /// Its alignment in bytes.
        pub align: usize,
        /// Reserved: 0.
        pub flags: c_uint,
    }

    /// A dynamic flag to register: its name.
    #[abi(c = "struct rte_mbuf_dynflag")]
    #[repr(C)]
    pub struct rte_mbuf_dynflag {
        /// The flag's name, ended by a zero byte.
        pub name: [c_char; 64],
        /// Reserved: 0.
        pub flags: c_uint,
    }
}

/// Copies `name` into a C name of 64 bytes.
///
/// # Panics
///
/// At build time in a constant, if the name and its zero byte do not fit.
const fn named(name: &CStr) -> [c_char; 64] {
    let bytes = name.to_bytes();
    assert!(
        bytes.len() < 64,
        "a dynamic field's name is at most 63 bytes"
    );
    let mut out = [0; 64];
    let mut i = 0;
    while i < bytes.len() {
        out[i] = bytes[i].cast_signed();
        i += 1;
    }
    out
}

impl rte_mbuf_dynfield {
    /// A field called `name`, of `size` bytes aligned to `align`.
    ///
    /// # Panics
    ///
    /// If `name` is longer than 63 bytes.
    #[must_use]
    pub const fn new(name: &CStr, size: usize, align: usize) -> Self {
        Self {
            name: named(name),
            size,
            align,
            flags: 0,
        }
    }
}

impl rte_mbuf_dynflag {
    /// A flag called `name`.
    ///
    /// # Panics
    ///
    /// If `name` is longer than 63 bytes.
    #[must_use]
    pub const fn new(name: &CStr) -> Self {
        Self {
            name: named(name),
            flags: 0,
        }
    }
}

/// The header's small functions that only do arithmetic in the packet. They call nothing and
/// reach no table, so none is a world call.
impl rte_mbuf {
    /// Where the packet's data starts in this segment (`rte_pktmbuf_mtod`).
    ///
    /// # Safety
    ///
    /// `buf_addr` and `data_off` are the packet's own: the header is one DPDK filled in.
    #[inline(always)]
    #[must_use]
    pub const unsafe fn data_ptr(&self) -> *mut u8 {
        // SAFETY: the caller's contract: the data starts inside the packet's buffer.
        unsafe { self.buf_addr.cast::<u8>().add(self.data_off as usize) }
    }

    /// The data of this segment (`rte_pktmbuf_mtod`, with `data_len`).
    ///
    /// # Safety
    ///
    /// As [`data_ptr`](Self::data_ptr); `data_len` bytes from there are initialised, and
    /// nothing writes them while the slice lives.
    #[inline(always)]
    #[must_use]
    pub const unsafe fn data(&self) -> &[u8] {
        // SAFETY: the caller's contract.
        let start = unsafe { self.data_ptr() };
        // SAFETY: the caller's contract: `data_len` initialised bytes, not written meanwhile.
        unsafe { core::slice::from_raw_parts(start, self.data_len as usize) }
    }

    /// The data of this segment, to write.
    ///
    /// # Safety
    ///
    /// As [`data`](Self::data); and the packet has one reference, this one.
    #[inline(always)]
    #[must_use]
    pub const unsafe fn data_mut(&mut self) -> &mut [u8] {
        // SAFETY: the caller's contract.
        let start = unsafe { self.data_ptr() };
        // SAFETY: the caller's contract: the bytes are this packet's alone.
        unsafe { core::slice::from_raw_parts_mut(start, self.data_len as usize) }
    }

    /// The room before the data (`rte_pktmbuf_headroom`).
    #[inline(always)]
    #[must_use]
    pub const fn headroom(&self) -> u16 {
        self.data_off
    }

    /// The room after the data in this segment (`rte_pktmbuf_tailroom`).
    #[inline(always)]
    #[must_use]
    pub const fn tailroom(&self) -> u16 {
        self.buf_len
            .wrapping_sub(self.data_off)
            .wrapping_sub(self.data_len)
    }

    /// The dynamic field registered at `offset`, read (`RTE_MBUF_DYNFIELD`).
    ///
    /// # Safety
    ///
    /// `offset` is what registering a field of type `T` answered, in this process's DPDK.
    #[inline(always)]
    #[must_use]
    pub const unsafe fn dynfield<T: Copy>(&self, offset: usize) -> T {
        // SAFETY: the caller's contract: `offset` is inside the header.
        let field = unsafe { core::ptr::from_ref(self).cast::<u8>().add(offset) };
        // SAFETY: the caller's contract: a `T` lies there. DPDK aligns a field as its
        // registration asked, which need not be `T`'s own alignment.
        unsafe { field.cast::<T>().read_unaligned() }
    }

    /// Makes `buf_addr` the packet's data buffer, with no copy (`rte_pktmbuf_attach_extbuf`).
    ///
    /// When the last packet that holds the buffer is freed, `shinfo`'s callback runs, inside
    /// that free or burst and on its thread.
    ///
    /// # Safety
    ///
    /// The packet is a direct one with one reference, fresh from a pool. `buf_addr` is valid
    /// for `buf_len` bytes, at `buf_iova` for a device, until the callback has run; `shinfo`
    /// is valid until then too, its callback is set, and its count is the number of packets
    /// that hold the buffer.
    #[inline(always)]
    pub const unsafe fn attach_extbuf(
        &mut self,
        buf_addr: *mut c_void,
        buf_iova: rte_iova_t,
        buf_len: u16,
        shinfo: *mut rte_mbuf_ext_shared_info,
    ) {
        self.buf_addr = buf_addr;
        self.buf_iova = buf_iova;
        self.buf_len = buf_len;
        self.data_len = 0;
        self.data_off = 0;
        self.ol_flags |= RTE_MBUF_F_EXTERNAL;
        self.shinfo = shinfo;
    }
}

#[cfg(test)]
mod tests;
