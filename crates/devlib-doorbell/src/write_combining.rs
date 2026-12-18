//! The doorbell that is a device's register, mapped write-combining, on x86-64.

#[cfg(not(miri))]
use core::arch::x86_64::_mm_sfence;
#[cfg(miri)]
use core::sync::atomic::fence;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::Doorbell;

/// A device's register in write-combining memory, rung by a CPU: ConnectX's `BlueFlame` register.
///
/// Write-combining memory is written through a buffer of the processor's, which x86-64 orders
/// against no other store and empties in its own time. So the store has an `sfence` before it,
/// which puts the record first, and one after it, which empties the buffer now.
#[derive(Debug, Clone, Copy)]
pub enum WriteCombining {}

/// Orders every store before it before every store after it, write-combining ones included.
#[inline(always)]
fn store_fence() {
    // Miri has no such instruction, and its memory needs none.
    #[cfg(not(miri))]
    // SAFETY: the instruction is SSE's, which every x86-64 processor has.
    unsafe {
        _mm_sfence();
    };
    #[cfg(miri)]
    fence(Ordering::SeqCst);
}

impl WriteCombining {
    /// Rings by copying the work itself into the register, 64 bytes at a time, where
    /// [`ring`](Doorbell::ring) stores its first 8: a device that takes it so does not read
    /// the work from memory. ConnectX calls it `BlueFlame`.
    ///
    /// # Safety
    ///
    /// - `register` is the queue's doorbell, 8-byte aligned and valid for writes of as many
    ///   bytes as `work` yields, and it takes such a copy.
    /// - No other thread stores to those bytes until this returns: the copy is many stores, and
    ///   the device would run a mixture of two.
    /// - The work is sound to carry out.
    #[inline(always)]
    pub unsafe fn push(register: *mut u64, work: impl Iterator<Item = [u64; 8]>) {
        store_fence();
        let mut to = register;
        for block in work {
            for word in block {
                // SAFETY: the caller's contract: an aligned word of the register's.
                unsafe { AtomicU64::from_ptr(to) }.store(word, Ordering::Relaxed);
                to = to.wrapping_add(1);
            }
        }
        store_fence();
    }
}

// SAFETY: x86-64 keeps stores to ordinary memory in order, so a release store is enough for the
// record; the first fence puts it before the register's store, and the second sends that now.
unsafe impl Doorbell for WriteCombining {
    #[inline(always)]
    unsafe fn record(record: *mut u32, value: u32) {
        // SAFETY: the caller's contract: an aligned word reached only by atomic accesses.
        unsafe { AtomicU32::from_ptr(record) }.store(value, Ordering::Release);
    }

    #[inline(always)]
    unsafe fn ring(register: *mut u64, value: u64) {
        store_fence();
        // SAFETY: the caller's contract. The register's page may be mapped for writing only:
        // the one access made through this is a store, and x86-64 has no page that can be
        // written and not read.
        unsafe { AtomicU64::from_ptr(register) }.store(value, Ordering::Release);
        store_fence();
    }
}
