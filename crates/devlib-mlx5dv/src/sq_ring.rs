// SPDX-License-Identifier: Linux-OpenIB
// The order of the stores and the fences is that of rdma-core's `providers/mlx5/qp.c`:
// Copyright (c) 2012 Mellanox Technologies, Inc.  All rights reserved.
// and `util/udma_barrier.h`:
// Copyright (c) 2005 Topspin Communications.  All rights reserved.

//! A send queue in memory, written directly: a request's segments, the doorbell record, the
//! doorbell.
//!
//! The card reads a request only once it is rung, so its segments are plain stores. Three words
//! are atomic, each an ordinary store in x86-64's code: the request's first word and the record,
//! which a simulated card reads beside them, and the doorbell.

use core::ffi::{c_int, c_uint};
use core::mem::size_of;
use core::sync::atomic::{AtomicU32, Ordering};

use devlib_doorbell::{Doorbell, WriteCombining};
use devlib_ibverbs::abi::ibv_qp;

use crate::abi::{
    MLX5_INLINE_SEG, MLX5_SEND_WQE_BB, MLX5_SND_DBR, mlx5_wqe_atomic_seg, mlx5_wqe_ctrl_seg,
    mlx5_wqe_data_seg, mlx5_wqe_raddr_seg, mlx5dv_qp,
};
use crate::catalogue::Inside;
use crate::codes::ENOMEM;
use crate::wqe::{Body, Wqe};

/// The unit a request is written in: every part of one starts at a multiple of it.
#[repr(C, align(16))]
struct Segment([u8; 16]);

/// How many bytes a segment takes.
const SEGMENT: usize = size_of::<Segment>();

/// How many segments a block holds.
const PER_BLOCK: usize = MLX5_SEND_WQE_BB / SEGMENT;

/// The longest queue whose full and empty the card's 16-bit counters tell apart, in blocks.
pub(crate) const MAX_BLOCKS: u32 = 1 << 15;

/// A send queue's memory, its registers and where it stands.
///
/// Its counters run freely over `u32`; the card's are their low 16 bits.
#[derive(Debug)]
pub struct SqRing {
    /// The queue, `blocks` blocks of 64 bytes.
    buf: *mut Segment,
    /// How many blocks, a power of two.
    blocks: u32,
    /// The block the next request starts at.
    next: u32,
    /// The block after the last one given back.
    retired: u32,
    /// How many blocks the request that starts at each block takes.
    taken: Box<[u8]>,
    record: *mut u32,
    register: *mut u64,
    /// How long one half of the register is.
    half: usize,
    /// Where the half that is rung next starts.
    offset: usize,
    /// Whether a short request is copied into the register whole.
    pushed: bool,
    qp_num: u32,
}

impl SqRing {
    /// The queue `at` says where is, with nothing outstanding.
    ///
    /// # Safety
    ///
    /// `at` is what `mlx5dv_init_obj` answered for a live pair that stays alive as long as this
    /// does, its queue a power of two of blocks, at most [`MAX_BLOCKS`], and nothing else posts
    /// to it.
    pub(crate) unsafe fn new(at: &mlx5dv_qp, qp_num: u32) -> Self {
        // SAFETY: the caller's contract: the record is two words.
        let record = unsafe { at.dbrec.add(MLX5_SND_DBR) };
        // SAFETY: as above; the card only reads it, and nothing else writes it.
        let posted = u32::from_be(unsafe { record.read() }) & 0xffff;
        Self {
            buf: at.sq.buf.cast(),
            blocks: at.sq.wqe_cnt,
            next: posted,
            retired: posted,
            taken: vec![0; at.sq.wqe_cnt as usize].into_boxed_slice(),
            record,
            register: at.bf.reg.cast(),
            half: at.bf.size as usize,
            offset: 0,
            pushed: false,
            qp_num,
        }
    }

    /// How many blocks are free.
    #[inline]
    pub(crate) fn room(&self) -> u32 {
        self.blocks - self.next.wrapping_sub(self.retired)
    }

    /// Copies short requests into the register from now on, where it takes them: whether it does.
    ///
    /// # Safety
    ///
    /// Nothing else stores to the register while a post runs, and its mapping is
    /// write-combining.
    pub(crate) unsafe fn push(&mut self) -> bool {
        // A register with no halves is the one the card takes 8 bytes by only.
        self.pushed = self.half != 0;
        self.pushed
    }

    /// The pair's number.
    #[inline]
    pub(crate) fn qp_num(&self) -> u32 {
        self.qp_num
    }

    /// Gives back the blocks up to the end of the request that starts at block `counter`.
    /// A counter that names none outstanding changes nothing.
    #[inline]
    pub(crate) fn retire(&mut self, counter: u16) {
        let outstanding = self.next.wrapping_sub(self.retired);
        let ahead = u32::from(counter).wrapping_sub(self.retired) & 0xffff;
        if ahead >= outstanding {
            return;
        }
        let slot = (u32::from(counter) & (self.blocks - 1)) as usize;
        // SAFETY: `slot` is below how many `taken` holds, one per block.
        let taken = u32::from(unsafe { *self.taken.get_unchecked(slot) });
        self.retired = self.retired.wrapping_add((ahead + taken).min(outstanding));
    }

    /// Segment `index` of the request that starts at block `at`, wrapped at the queue's end.
    #[inline(always)]
    fn segment(&self, at: u32, index: usize) -> *mut Segment {
        let segments = self.blocks as usize * PER_BLOCK;
        let start = (at & (self.blocks - 1)) as usize * PER_BLOCK;
        // Inside the queue: its length is a power of two, and the index is masked with it.
        self.buf.wrapping_add((start + index) & (segments - 1))
    }

    /// Block `i` of the request that starts at block `at` and whose first 8 bytes are `first`.
    #[inline(always)]
    fn block(&self, at: u32, i: usize, first: u64) -> [u64; 8] {
        let block = self.segment(at, i * PER_BLOCK).cast::<[u64; 8]>();
        // SAFETY: a block of the queue's memory, which the request was written into.
        let mut words = unsafe { block.read() };
        if i == 0 {
            // Stored as two words just now: loaded as one, it would wait for both.
            words[0] = first;
        }
        words
    }

    /// Writes `data` into the request at block `at`, its length first, from segment `index` on.
    ///
    /// # Safety
    ///
    /// The queue has room for it there, and it is shorter than 2^31 bytes.
    #[inline(always)]
    unsafe fn copy_in(&self, at: u32, mut index: usize, data: &[u8]) {
        let (from, len) = (data.as_ptr(), data.len());
        #[expect(clippy::cast_possible_truncation, reason = "the caller's contract")]
        let count = len as u32 | MLX5_INLINE_SEG;
        let first = self.segment(at, index);
        // SAFETY: the segment is free, by the caller's contract.
        unsafe { first.cast::<u32>().write(count.to_be()) };
        let mut to = first.cast::<u8>().wrapping_add(4);
        let mut done = 0;
        // To the end of the first segment, then whole segments: none crosses the wrap.
        if len >= SEGMENT - 4 {
            // SAFETY: 12 bytes of `data`, into the 12 left of the segment.
            unsafe { copy::<{ SEGMENT - 4 }>(from, to) };
            done = SEGMENT - 4;
            index += 1;
            while len - done >= SEGMENT {
                // SAFETY: 16 bytes of `data` are left, and the segment is free, as above.
                unsafe { copy::<SEGMENT>(from.wrapping_add(done), self.segment(at, index).cast()) };
                done += SEGMENT;
                index += 1;
            }
            to = self.segment(at, index).cast();
        }
        // Less than a segment is left.
        while done < len {
            // SAFETY: one byte of `data`, into a byte of one segment.
            unsafe { copy::<1>(from.wrapping_add(done), to) };
            to = to.wrapping_add(1);
            done += 1;
        }
    }

    /// Writes `wqe` and rings the card. `false` where its blocks do not fit: nothing is written.
    ///
    /// # Safety
    ///
    /// What [`Sq::post`](crate::Sq::post) asks, with the request's inline data within what the
    /// pair was made for.
    #[inline(always)]
    pub(crate) unsafe fn post(&mut self, wqe: &Wqe<'_>) -> bool {
        let head = 1 + usize::from(wqe.remote.is_some()) + usize::from(wqe.operands.is_some());
        let segments = head
            + match wqe.body {
                Body::Empty => 0,
                Body::Registered(_) => 1,
                Body::Inline(data) => (4 + data.len()).div_ceil(SEGMENT),
            };
        let blocks = (segments * SEGMENT).div_ceil(MLX5_SEND_WQE_BB);
        if blocks > self.room() as usize {
            return false;
        }
        // `blocks` is within the queue's, and `segments` within the 6 bits the card gives it:
        // the pair was made for this much inline data.
        #[expect(clippy::cast_possible_truncation, reason = "bounded just above")]
        let (blocks, segments) = (blocks as u32, segments as u32);
        let at = self.next;
        let mut index = 1;
        if let Some(remote) = wqe.remote {
            let segment = mlx5_wqe_raddr_seg {
                raddr: remote.iova.to_be(),
                rkey: remote.rkey.to_be(),
                reserved: 0,
            };
            // SAFETY: the queue has room for the request, so the segment is free; it is aligned,
            // as every 16 bytes of the queue are.
            unsafe {
                self.segment(at, index)
                    .cast::<mlx5_wqe_raddr_seg>()
                    .write(segment)
            };
            index += 1;
        }
        if let Some((stored, compared)) = wqe.operands {
            let segment = mlx5_wqe_atomic_seg {
                swap_add: stored.to_be(),
                compare: compared.to_be(),
            };
            // SAFETY: as above.
            unsafe {
                self.segment(at, index)
                    .cast::<mlx5_wqe_atomic_seg>()
                    .write(segment)
            };
            index += 1;
        }
        match wqe.body {
            Body::Empty => {}
            Body::Registered(local) => {
                let segment = mlx5_wqe_data_seg {
                    byte_count: local.len().get().to_be(),
                    lkey: local.lkey().to_be(),
                    addr: local.iova().to_be(),
                };
                // SAFETY: as above.
                unsafe {
                    self.segment(at, index)
                        .cast::<mlx5_wqe_data_seg>()
                        .write(segment)
                };
            }
            Body::Inline(data) => {
                // SAFETY: as above, for every segment counted.
                unsafe { self.copy_in(at, index, data) };
            }
        }
        let first = (((at & 0xffff) << 8) | wqe.opcode.0).to_be();
        let named = ((self.qp_num << 8) | segments).to_be();
        let control = self.segment(at, 0).cast::<mlx5_wqe_ctrl_seg>();
        let rest = mlx5_wqe_ctrl_seg {
            opmod_idx_opcode: 0,
            qpn_ds: named,
            signature: 0,
            dci_stream_channel_id: [0; 2],
            fm_ce_se: flags(wqe.flags),
            imm: wqe.imm.to_be(),
        };
        // SAFETY: as above.
        unsafe { control.write(rest) };
        // SAFETY: the segment's first word, aligned. A simulated card reads it, so it is stored
        // whole.
        let word = unsafe { AtomicU32::from_ptr(control.cast()) };
        word.store(first, Ordering::Relaxed);

        let slot = (at & (self.blocks - 1)) as usize;
        let taken = self.taken.as_mut_ptr().wrapping_add(slot);
        #[expect(clippy::cast_possible_truncation, reason = "63 segments are 16 blocks")]
        let count = blocks as u8;
        // SAFETY: `slot` is below how many `taken` holds, one per block.
        unsafe { taken.write(count) };
        self.next = at.wrapping_add(blocks);
        // SAFETY: the pair's record, and the request below the new count is written.
        unsafe { WriteCombining::record(self.record, (self.next & 0xffff).to_be()) };
        let register = self.register.wrapping_byte_add(self.offset);
        // The request's first 8 bytes, as they lie in memory.
        let rung = u64::from(first) | (u64::from(named) << 32);
        if self.pushed && segments > 1 && segments as usize * SEGMENT <= self.half {
            let blocks = (0..blocks as usize).map(|i| self.block(at, i, rung));
            // SAFETY: the half of the register that is next, which holds the request, and which
            // `push` was promised for this queue alone; the rest is the caller's contract.
            unsafe { WriteCombining::push(register, blocks) };
        } else {
            // SAFETY: the pair's register, 8-byte aligned; the request is sound to carry out, by
            // the caller's contract.
            unsafe { WriteCombining::ring(register, rung) };
        }
        self.offset ^= self.half;
        true
    }
}

/// The control segment's flags: one byte, the only one `mlx5_wqe_ctrl` has bits in.
#[inline(always)]
fn flags(bits: c_uint) -> u8 {
    bits.to_le_bytes()[0]
}

/// Copies `N` bytes.
///
/// # Safety
///
/// `from` is valid for a read of `N` bytes and `to` for a write.
#[inline(always)]
unsafe fn copy<const N: usize>(from: *const u8, to: *mut u8) {
    // SAFETY: the caller's contract; a byte array is aligned anywhere.
    let bytes = unsafe { from.cast::<[u8; N]>().read() };
    // SAFETY: as above.
    unsafe { to.cast::<[u8; N]>().write(bytes) };
}

/// The body of `mlx5dv.post`: 0, or `ENOMEM` where the request's blocks do not fit.
///
/// # Safety
///
/// The entry's contract.
#[inline(always)]
pub(crate) unsafe fn post<W, T, const ALWAYS: bool>(
    _: Inside<'_, crate::catalogue::post, W, T, ALWAYS>,
    _: *mut ibv_qp,
    queue: &mut SqRing,
    wqe: &Wqe<'_>,
) -> c_int {
    // SAFETY: the caller's contract.
    if unsafe { queue.post(wqe) } {
        0
    } else {
        ENOMEM.get()
    }
}

#[cfg(test)]
mod tests;
