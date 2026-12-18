//! The trait, and the doorbell that is a word in ordinary memory.

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// How one party tells a device there is work.
///
/// Values are stored as given: the byte order is the device's, and the caller's to make.
///
/// # Safety
///
/// `record` makes every earlier store visible to the device before its own. `ring` makes the
/// record visible before its own store, and that store reaches the device without waiting for a
/// later one.
pub unsafe trait Doorbell {
    /// Stores the queue's doorbell record, a word in memory.
    ///
    /// # Safety
    ///
    /// `record` is the queue's record, aligned and valid for a write, reached only by atomic
    /// accesses, and the work below `value` is written.
    unsafe fn record(record: *mut u32, value: u32);

    /// Stores the queue's doorbell.
    ///
    /// # Safety
    ///
    /// `register` is the queue's doorbell, aligned and valid for an 8-byte write, reached only
    /// by atomic accesses, and the work `value` names is sound to carry out.
    unsafe fn ring(register: *mut u64, value: u64);
}

/// A doorbell in ordinary memory, rung by a CPU: the tail of a ring two processors share.
#[derive(Debug, Clone, Copy)]
pub enum Memory {}

// SAFETY: a release store is visible after every store before it, and ordinary memory holds no
// store back for a later one.
unsafe impl Doorbell for Memory {
    #[inline(always)]
    unsafe fn record(record: *mut u32, value: u32) {
        // SAFETY: the caller's contract: an aligned word reached only by atomic accesses.
        unsafe { AtomicU32::from_ptr(record) }.store(value, Ordering::Release);
    }

    #[inline(always)]
    unsafe fn ring(register: *mut u64, value: u64) {
        // SAFETY: as above.
        unsafe { AtomicU64::from_ptr(register) }.store(value, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::{Doorbell, Memory};

    /// Rings `D` over words of its own and checks both stores.
    pub fn stores_both<D: Doorbell>() {
        let (mut record, mut register) = (0_u32, 0_u64);
        // SAFETY: a live, aligned word of this function's own; there is no device.
        unsafe { D::record(&raw mut record, 7) };
        // SAFETY: as above.
        unsafe { D::ring(&raw mut register, 0x0102_0304_0506_0708) };
        assert_eq!((record, register), (7, 0x0102_0304_0506_0708));
    }

    #[test]
    fn each_way_of_ringing_stores_the_record_and_the_doorbell() {
        stores_both::<Memory>();
        #[cfg(target_arch = "x86_64")]
        stores_both::<crate::WriteCombining>();
    }
}
