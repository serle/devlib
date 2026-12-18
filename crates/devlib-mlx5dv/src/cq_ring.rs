// SPDX-License-Identifier: Linux-OpenIB
// The order of the loads, the stores and the fences is that of rdma-core's
// `providers/mlx5/cq.c`:
// Copyright (c) 2012 Mellanox Technologies, Inc.  All rights reserved.
// and `util/udma_barrier.h`:
// Copyright (c) 2005 Topspin Communications.  All rights reserved.

//! A completion queue in memory, read directly: the next completion, the consumer index that
//! gives its place back, and the word the queue is armed with.

#[cfg(not(miri))]
use core::arch::x86_64::_mm_lfence;
use core::marker::PhantomData;
use core::ptr::NonNull;
use core::sync::atomic::Ordering;

use devlib_doorbell::{Doorbell, WriteCombining};
use devlib_ibverbs::abi::ibv_cq;
use worldports::{AtomicWord, Threads, World};

use crate::abi::{
    MLX5_CQ_ARM_DB, MLX5_CQ_DB_REQ_NOT, MLX5_CQ_DB_REQ_NOT_SOL, MLX5_CQ_DOORBELL, MLX5_CQ_SET_CI,
    MLX5_CQE_OWNER_MASK, mlx5_cqe_opcode, mlx5_cqe64, mlx5dv_cq,
};
use crate::catalogue::Inside;
use crate::cqe::Cqe;

/// Which completion an armed queue raises its event for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arm {
    /// The next one not yet polled.
    Next,
    /// The next one that is solicited, or that says a request failed.
    Solicited,
}

/// A completion queue's memory, its registers and where it stands.
#[derive(Debug)]
pub struct CqRing {
    /// The queue, `entries` completions of 64 bytes.
    buf: NonNull<mlx5_cqe64>,
    /// How many entries, a power of two.
    entries: u32,
    /// The consumer index: how many completions were taken.
    taken: u32,
    /// How many events its channel delivered.
    events: u32,
    record: *mut u32,
    /// The word it is armed with, in its page.
    doorbell: *mut u64,
    number: u32,
}

impl CqRing {
    /// The queue `at` says where is; `None` where it says nowhere.
    ///
    /// # Safety
    ///
    /// `at` is what `mlx5dv_init_obj` answered for a live queue that stays alive as long as
    /// this does, a power of two of 64-byte completions, and nothing else polls or arms it.
    pub(crate) unsafe fn new(at: &mlx5dv_cq) -> Option<Self> {
        // SAFETY: the caller's contract: the record is two words.
        let consumed = unsafe { at.dbrec.add(MLX5_CQ_SET_CI) };
        // SAFETY: as above; the card only reads it, and nothing else writes it.
        let taken = u32::from_be(unsafe { consumed.read() }) & 0xff_ffff;
        let doorbell = at.cq_uar.cast::<u8>().wrapping_add(MLX5_CQ_DOORBELL);
        Some(Self {
            buf: NonNull::new(at.buf.cast())?,
            entries: at.cqe_cnt,
            taken,
            events: 0,
            record: at.dbrec,
            doorbell: doorbell.cast(),
            number: at.cqn,
        })
    }

    /// The next completion, if the card has written it.
    #[inline]
    pub(crate) fn poll<W: World>(&mut self, w: &W) -> Option<Cqe<'_>> {
        let index = (self.taken & (self.entries - 1)) as usize;
        // SAFETY: the index is below the queue's length.
        let entry = unsafe { self.buf.add(index) };
        // SAFETY: the projection stays inside the entry.
        let owner = unsafe { &raw mut (*entry.as_ptr()).op_own };
        // SAFETY: the queue lives as long as `self`, and this is the one byte both sides reach
        // at once: the card writes it last, and here it is only loaded.
        let owner = unsafe { <W::Threads as Threads>::Atomic::<u8>::from_ptr(owner) };
        let owner = owner.load(Ordering::Acquire);
        let this_lap = (owner & MLX5_CQE_OWNER_MASK != 0) == (self.taken & self.entries != 0);
        if u32::from(owner >> 4) == mlx5_cqe_opcode::INVALID.0 || !this_lap {
            w.threads().idle_hint();
            return None;
        }
        load_fence();
        self.taken = self.taken.wrapping_add(1);
        Some(Cqe {
            entry,
            record: self.record.wrapping_add(MLX5_CQ_SET_CI),
            taken: self.taken,
            queue: PhantomData,
        })
    }

    /// Counts one event of the channel's.
    #[inline]
    pub(crate) fn count_event(&mut self) {
        self.events = self.events.wrapping_add(1);
    }

    /// Arms the queue.
    ///
    /// # Safety
    ///
    /// The queue is this value's own, as [`new`](Self::new) asks.
    #[inline(always)]
    pub(crate) unsafe fn arm(&mut self, which: Arm) {
        let asked = match which {
            Arm::Next => MLX5_CQ_DB_REQ_NOT,
            Arm::Solicited => MLX5_CQ_DB_REQ_NOT_SOL,
        };
        let word = ((self.events & 3) << 28) | asked | (self.taken & 0xff_ffff);
        let record = self.record.wrapping_add(MLX5_CQ_ARM_DB);
        // SAFETY: the queue's own record, which holds two words.
        unsafe { WriteCombining::record(record, word.to_be()) };
        let rung = (u64::from(word) << 32) | u64::from(self.number);
        // SAFETY: the queue's own register; what it names is an event.
        unsafe { WriteCombining::ring(self.doorbell, rung.to_be()) };
    }
}

/// Orders every load before it before every load after it: the byte that says whose a
/// completion is, before the rest of it.
#[inline(always)]
fn load_fence() {
    // Miri has no such instruction; the acquiring load orders its memory.
    #[cfg(not(miri))]
    // SAFETY: the instruction is SSE2's, which every x86-64 processor has.
    unsafe {
        _mm_lfence();
    };
}

/// The body of `mlx5dv.arm`.
///
/// # Safety
///
/// The entry's contract.
#[inline(always)]
pub(crate) unsafe fn arm<W, T, const ALWAYS: bool>(
    _: Inside<'_, crate::catalogue::arm, W, T, ALWAYS>,
    _: *mut ibv_cq,
    queue: &mut CqRing,
    which: Arm,
) {
    // SAFETY: the caller's contract.
    unsafe { queue.arm(which) };
}

#[cfg(test)]
mod tests;
