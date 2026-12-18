// SPDX-License-Identifier: BSD-3-Clause
// Transcribed from DPDK's `rte_ethdev.h`, `rte_mempool.h` and `rte_mbuf.h`:
// Copyright(c) 2010-2017 Intel Corporation
// Copyright(c) 2010-2014 Intel Corporation.
// Copyright(c) 2016 6WIND S.A.
// Copyright(c) 2022 SmartShare Systems
// Copyright 2014 6WIND S.A.

//! The three functions DPDK's headers compile into each C program, written again in Rust:
//! `rte_eth_rx_burst`, `rte_eth_tx_burst` and `rte_pktmbuf_alloc_bulk`.
//!
//! Each reads a table in the library's memory and jumps through it, so nothing in the library
//! exports it. Each is the body of one entry of the catalogue, which writes the methods around
//! it. A transcription adds no policy: no retry, no batching, no check the header does not
//! make. What each assumes of the build of DPDK is in [`abi::ASSUMES`](crate::abi::ASSUMES).
//!
//! The library writes the memory these read while the program runs, so no reference to it is
//! ever made: every read is through a raw pointer. A word the library writes plainly is read
//! plainly, under DPDK's own rule that no burst runs while its port starts or stops. The
//! callback lists are written atomically while bursts run, and are read atomically.

use core::ffi::{c_int, c_uint, c_void};
use core::sync::atomic::{AtomicPtr, Ordering};

use devlib::{Binds, ThreadLocal};
use worldports::{Threads, World};

use crate::abi::{self, rte_mbuf};
use crate::catalogue::{
    Inside, rte_eth_call_rx_callbacks, rte_eth_call_tx_callbacks, rte_eth_fp_ops,
    rte_mempool_ops_table,
};

/// The longest burst the C functions can be asked for: their count is 16 bits.
#[inline(always)]
fn count(pkts: &[*mut rte_mbuf]) -> u16 {
    u16::try_from(pkts.len()).unwrap_or(u16::MAX)
}

/// `rte_eth_rx_burst`: the driver's receive function on the queue, then the queue's callbacks.
///
/// An empty burst that ran no callback gives the world's idle hint: nothing of the program's
/// ran, so the thread is waiting.
///
/// # Safety
///
/// `port` is started and `queue` was set up on it; one thread at a time uses the queue, and no
/// thread starts, stops, configures or closes the port meanwhile.
#[inline(always)]
pub(crate) unsafe fn rx_burst<W: World, T, const ALWAYS: bool>(
    table: Inside<'_, crate::catalogue::rx_burst, W, T, ALWAYS>,
    port: u16,
    queue: u16,
    pkts: &mut [*mut rte_mbuf],
) -> u16
where
    T: Binds<rte_eth_fp_ops> + Binds<rte_eth_call_rx_callbacks>,
{
    let max = count(pkts);
    // SAFETY: `port` is a port's number, below the table's length.
    let row = unsafe { table.global::<rte_eth_fp_ops>().element(usize::from(port)) };
    // SAFETY: the port is started, and the library does not write its row while a burst runs.
    let row = unsafe { row.as_ptr().read() };
    let queues = row.rxq;
    // SAFETY: `queue` was set up, so it is inside the array.
    let slot = unsafe { queues.data.add(usize::from(queue)) };
    // SAFETY: the array is written only while the port is configured, never during a burst.
    let qd = unsafe { slot.read() };
    // SAFETY: a row always holds a function: the driver's, or one that answers 0.
    let burst = unsafe { row.rx_pkt_burst.unwrap_unchecked() };
    // SAFETY: the driver's contract is this function's: its queue's data, and room for `max`.
    let received = unsafe { burst(qd, pkts.as_mut_ptr(), max) };
    // SAFETY: `queue` is inside the array.
    let slot = unsafe { queues.clbk.add(usize::from(queue)) };
    // SAFETY: the word is valid and aligned, and the library writes it atomically.
    let callbacks = unsafe { AtomicPtr::from_ptr(slot) };
    // Acquire stands in for the dependency DPDK relies on between this load and the reads
    // through the pointer.
    let callback = callbacks.load(Ordering::Acquire);
    if callback.is_null() {
        if received == 0 {
            table.world().threads().idle_hint();
        }
        return received;
    }
    // SAFETY: the packets are the caller's now, and the list is the queue's.
    unsafe {
        table.rte_eth_call_rx_callbacks(port, queue, pkts.as_mut_ptr(), received, max, callback)
    }
}

/// `rte_eth_tx_burst`: the queue's callbacks, then the driver's send function.
///
/// # Safety
///
/// As [`rx_burst`], for a transmit queue; each packet is the caller's own.
#[inline(always)]
pub(crate) unsafe fn tx_burst<W: World, T, const ALWAYS: bool>(
    table: Inside<'_, crate::catalogue::tx_burst, W, T, ALWAYS>,
    port: u16,
    queue: u16,
    pkts: &mut [*mut rte_mbuf],
) -> u16
where
    T: Binds<rte_eth_fp_ops> + Binds<rte_eth_call_tx_callbacks>,
{
    let mut sending = count(pkts);
    // SAFETY: `port` is a port's number, below the table's length.
    let row = unsafe { table.global::<rte_eth_fp_ops>().element(usize::from(port)) };
    // SAFETY: the port is started, and the library does not write its row while a burst runs.
    let row = unsafe { row.as_ptr().read() };
    let queues = row.txq;
    // SAFETY: `queue` was set up, so it is inside the array.
    let slot = unsafe { queues.data.add(usize::from(queue)) };
    // SAFETY: the array is written only while the port is configured, never during a burst.
    let qd = unsafe { slot.read() };
    // SAFETY: `queue` is inside the array.
    let slot = unsafe { queues.clbk.add(usize::from(queue)) };
    // SAFETY: the word is valid and aligned, and the library writes it atomically.
    let callbacks = unsafe { AtomicPtr::from_ptr(slot) };
    let callback = callbacks.load(Ordering::Acquire);
    if !callback.is_null() {
        // SAFETY: the packets are the caller's, and the list is the queue's.
        sending = unsafe {
            table.rte_eth_call_tx_callbacks(port, queue, pkts.as_mut_ptr(), sending, callback)
        };
    }
    // SAFETY: a row always holds a function: the driver's, or one that answers 0.
    let burst = unsafe { row.tx_pkt_burst.unwrap_unchecked() };
    // SAFETY: the driver's contract is this function's: its queue's data, and `sending`
    // packets of the caller's.
    unsafe { burst(qd, pkts.as_mut_ptr(), sending) }
}

/// `rte_pktmbuf_alloc_bulk`: the thread's cache, then the pool's own dequeue; then each header
/// reset.
///
/// # Safety
///
/// `lcore` is the calling thread's handle, and `pool` is a live pool of packets.
#[inline(always)]
pub(crate) unsafe fn alloc_bulk<W: World, T, const ALWAYS: bool>(
    table: Inside<'_, crate::catalogue::alloc_bulk, W, T, ALWAYS>,
    lcore: &ThreadLocal<'_, c_uint>,
    pool: *mut abi::rte_mempool,
    pkts: &mut [*mut rte_mbuf],
) -> c_int
where
    T: Binds<rte_mempool_ops_table>,
{
    // More than a pool can hold: the header's count is 32 bits, and no pool has that many.
    let Ok(n) = u32::try_from(pkts.len()) else {
        return -crate::codes::ENOENT.get();
    };
    let ops = table.global::<rte_mempool_ops_table>().as_ptr().as_ptr();
    let lcore = lcore.read();
    // SAFETY: the caller's contract; `pkts` has room for `n`.
    let rc = unsafe { take(ops, lcore, pool, pkts.as_mut_ptr().cast(), n) };
    if rc != 0 {
        return rc;
    }
    for &m in pkts.iter() {
        // SAFETY: the pool just handed `m` out: a packet's header, and this thread's alone.
        unsafe { reset(m) };
    }
    0
}

/// What `rte_pktmbuf_reset` does to one packet, less the two fields every free packet already
/// has right (`next` and `nb_segs`), as `rte_mbuf_raw_reset_bulk` leaves them too.
///
/// The header's bulk form reads the room and the pinned-buffer flag from the pool's private
/// area, whose place depends on how many lcores DPDK was built for. This reads the same two
/// facts from the packet itself, as the header's own single-packet form does: its buffer's
/// length, and the flag a pinned buffer keeps while it is free.
/// For a packet the library's own free left, the two give the same packet; the cost is two
/// loads per packet. The crate's `memory` test allocates in bulk from a pool of pinned buffers,
/// the one kind of pool where the flag is set, and compares every field.
///
/// # Safety
///
/// `m` is a free packet's header that only this thread holds.
#[inline(always)]
unsafe fn reset(m: *mut rte_mbuf) {
    // SAFETY: the caller's contract: `m` is valid for reads and writes.
    unsafe { (*m).pkt_len = 0 };
    // SAFETY: as above.
    unsafe { (*m).tx_offload = 0 };
    // SAFETY: as above.
    unsafe { (*m).vlan_tci = 0 };
    // SAFETY: as above.
    unsafe { (*m).vlan_tci_outer = 0 };
    // SAFETY: as above.
    unsafe { (*m).port = abi::RTE_MBUF_PORT_INVALID };
    // SAFETY: as above.
    unsafe { (*m).ol_flags &= abi::RTE_MBUF_F_EXTERNAL };
    // SAFETY: as above.
    unsafe { (*m).packet_type = 0 };
    // SAFETY: as above.
    let room = unsafe { (*m).buf_len };
    // SAFETY: as above.
    unsafe { (*m).data_off = abi::RTE_PKTMBUF_HEADROOM.min(room) };
    // SAFETY: as above.
    unsafe { (*m).data_len = 0 };
}

/// `rte_mempool_ops_dequeue_bulk`: the pool driver's own dequeue, all or none.
///
/// # Safety
///
/// `mp` is a live pool, `ops` the library's table of pool drivers, and `to` has room for `n`.
#[inline(always)]
unsafe fn dequeue(
    ops: *const abi::rte_mempool_ops_table,
    mp: *mut abi::rte_mempool,
    to: *mut *mut c_void,
    n: u32,
) -> c_int {
    // SAFETY: the pool is live; its driver's index does not change after it is created.
    let index = unsafe { (*mp).ops_index };
    // SAFETY: the table is the library's, so the field is inside it.
    let drivers = unsafe { &raw const (*ops).ops }.cast::<abi::rte_mempool_ops>();
    // SAFETY: a live pool's index names a registered driver, inside the table.
    let driver = unsafe { drivers.add(index.cast_unsigned() as usize) };
    // SAFETY: a registered driver's row is written once, before any pool uses it.
    let take = unsafe { (*driver).dequeue };
    // SAFETY: every pool driver has a dequeue: the library refuses to register one without.
    let take = unsafe { take.unwrap_unchecked() };
    // SAFETY: the driver's contract is this function's.
    unsafe { take(mp, to, n) }
}

/// `rte_mempool_generic_get` with the calling thread's default cache
/// (`rte_mempool_default_cache`, `rte_mempool_do_generic_get`).
///
/// # Safety
///
/// As [`dequeue`]; `lcore` is the calling thread's lcore number, so its cache is this thread's
/// alone.
#[inline(always)]
unsafe fn take(
    ops: *const abi::rte_mempool_ops_table,
    lcore: c_uint,
    mp: *mut abi::rte_mempool,
    to: *mut *mut c_void,
    n: u32,
) -> c_int {
    // SAFETY: the pool is live, and this field is set when it is created.
    let cache_size = unsafe { (*mp).cache_size };
    // No cache: a pool made without one, or a thread DPDK does not know.
    if cache_size == 0 || lcore == abi::LCORE_ID_ANY {
        // SAFETY: the caller's contract.
        return unsafe { dequeue(ops, mp, to, n) };
    }
    // SAFETY: the pool is live.
    let caches = unsafe { (*mp).local_cache };
    // SAFETY: a pool with caches has one per lcore, and `lcore` is one.
    let cache = unsafe { caches.add(lcore as usize) };
    // SAFETY: the cache is this thread's alone.
    let objs = unsafe { &raw mut (*cache).objs }.cast::<*mut c_void>();
    // SAFETY: as above.
    let had = unsafe { (*cache).len };
    // SAFETY: as above.
    let size = unsafe { (*cache).size };
    // The cache is a stack: the hottest objects first, from its top.
    let hot = n.min(had);
    for i in 0..hot as usize {
        // SAFETY: `had - 1 - i` is inside the cache's objects.
        let from = unsafe { objs.add(had as usize - 1 - i) };
        // SAFETY: the cache's first `had` objects are written.
        let obj = unsafe { from.read() };
        // SAFETY: `i` is inside `to`.
        let slot = unsafe { to.add(i) };
        // SAFETY: the caller's room is valid for the write.
        unsafe { slot.write(obj) };
    }
    // SAFETY: the cache is this thread's alone.
    unsafe { (*cache).len = had - hot };
    let rest = n - hot;
    if rest == 0 {
        return 0;
    }
    // SAFETY: `hot` objects were written, so the rest start there, inside `to`.
    let to = unsafe { to.add(hot as usize) };
    // Refill the cache and take the rest from it, unless that would overflow its room.
    if rest <= abi::RTE_MEMPOOL_CACHE_MAX_SIZE {
        // SAFETY: the cache has room for twice the largest size; it is empty now.
        let filled = unsafe { dequeue(ops, mp, objs, size + rest) };
        if filled >= 0 {
            let top = (size + rest) as usize;
            for i in 0..rest as usize {
                // SAFETY: the dequeue filled `top` objects, and `top - 1 - i` is one.
                let from = unsafe { objs.add(top - 1 - i) };
                // SAFETY: as above.
                let obj = unsafe { from.read() };
                // SAFETY: `i` is inside the rest of `to`.
                let slot = unsafe { to.add(i) };
                // SAFETY: the caller's room is valid for the write.
                unsafe { slot.write(obj) };
            }
            // SAFETY: the cache is this thread's alone.
            unsafe { (*cache).len = size };
            return 0;
        }
    }
    // Straight from the pool: the cache could not be refilled, or the request is too long.
    // SAFETY: the caller's contract; the rest of `to` has room for `rest`.
    let rc = unsafe { dequeue(ops, mp, to, rest) };
    if rc < 0 {
        // Nothing is handed out: what was copied from the cache is still in it.
        // SAFETY: the cache is this thread's alone.
        unsafe { (*cache).len = hot };
    }
    rc
}

#[cfg(test)]
mod tests;
