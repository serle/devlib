//! One completion, read where the card wrote it: [`Cqe`].

use core::fmt;
use core::marker::PhantomData;
use core::ptr::NonNull;
use core::slice;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::abi::{
    MLX5_INLINE_SCATTER_32, mlx5_cqe_opcode, mlx5_cqe_syndrome, mlx5_cqe64, mlx5_err_cqe,
};

/// How many bytes of data a completion can carry.
const CARRIED: usize = 32;

/// The bits of `op_own` that say where a completion's data is.
const FORMAT: u8 = 0xc;

/// A completion, in place (the card's completion queue entry).
///
/// Its place is the card's again when this is dropped; until then the queue gives no other. So
/// whatever is read from it borrows it.
///
/// Give it to [`Sq::retire`](crate::Sq::retire): nothing else frees the send queue's blocks.
///
/// ```compile_fail,E0499
/// fn two<W: worldports::World>(cq: &mut devlib_mlx5dv::Cq<W>) {
///     let first = cq.poll();
///     let second = cq.poll(); // the first is still held
///     drop((first, second));
/// }
/// ```
pub struct Cqe<'c> {
    pub(crate) entry: NonNull<mlx5_cqe64>,
    pub(crate) record: *mut u32,
    /// The consumer index once this one is given back.
    pub(crate) taken: u32,
    pub(crate) queue: PhantomData<&'c mut ()>,
}

impl Cqe<'_> {
    /// The entry as any completion lies in it.
    #[inline(always)]
    fn entry(&self) -> &mlx5_cqe64 {
        // SAFETY: the card wrote the entry whole, and leaves it alone until the consumer index
        // passes it, when `self` is dropped. Every bit pattern is a value.
        unsafe { self.entry.as_ref() }
    }

    /// The entry as a failure lies in it; `None` for a completion that is none.
    #[inline(always)]
    fn failure(&self) -> Option<&mlx5_err_cqe> {
        let failed = matches!(
            self.opcode(),
            mlx5_cqe_opcode::REQ_ERR | mlx5_cqe_opcode::RESP_ERR
        );
        // SAFETY: as `entry`, for a type of the same size and no greater alignment.
        failed.then(|| unsafe { self.entry.cast().as_ref() })
    }

    /// What it is of: `REQ` for a request that succeeded, `REQ_ERR` for one that failed.
    #[inline]
    #[must_use]
    pub fn opcode(&self) -> mlx5_cqe_opcode {
        mlx5_cqe_opcode(u32::from(self.entry().op_own >> 4))
    }

    /// Why the request failed; `None` for one that succeeded.
    #[inline]
    #[must_use]
    pub fn syndrome(&self) -> Option<mlx5_cqe_syndrome> {
        let failure = self.failure()?;
        Some(mlx5_cqe_syndrome(u32::from(failure.syndrome)))
    }

    /// The firmware's own code for the failure, for a log: it differs between firmwares, and
    /// nothing may depend on it.
    #[inline]
    #[must_use]
    pub fn vendor_syndrome(&self) -> Option<u8> {
        Some(self.failure()?.vendor_err_synd)
    }

    /// The index of the request's first block, as the card counts them.
    #[inline]
    #[must_use]
    pub fn wqe_counter(&self) -> u16 {
        u16::from_be(self.entry().wqe_counter)
    }

    /// The number of the queue pair it is of.
    #[inline]
    #[must_use]
    pub fn qp_num(&self) -> u32 {
        u32::from_be(self.entry().sop_drop_qpn) & 0xff_ffff
    }

    /// How many bytes were moved, for a read or an atomic.
    #[inline]
    #[must_use]
    pub fn byte_len(&self) -> u32 {
        u32::from_be(self.entry().byte_cnt)
    }

    /// The data the card put here and not in the request's [`Local`](crate::Local): a read's
    /// answer of up to 32 bytes, or an atomic's, on a pair made with `sq_sig_all`. `None` where
    /// it is in the `Local`.
    ///
    /// An atomic's 8 bytes are big-endian here (`u64::from_be_bytes`), and in the machine's own
    /// order in a `Local`.
    #[inline]
    #[must_use]
    pub fn inline_data(&self) -> Option<&[u8]> {
        if self.entry().op_own & FORMAT != MLX5_INLINE_SCATTER_32 {
            return None;
        }
        let len = (self.byte_len() as usize).min(CARRIED);
        // SAFETY: the entry's first 32 bytes, which the card leaves alone while `self` lives.
        Some(unsafe { slice::from_raw_parts(self.entry.as_ptr().cast(), len) })
    }
}

impl Drop for Cqe<'_> {
    /// Gives its place back to the card.
    #[inline]
    fn drop(&mut self) {
        // SAFETY: the queue's record, aligned, which lives as long as the queue.
        let record = unsafe { AtomicU32::from_ptr(self.record) };
        record.store((self.taken & 0xff_ffff).to_be(), Ordering::Release);
    }
}

impl fmt::Debug for Cqe<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cqe")
            .field("opcode", &self.opcode())
            .field("syndrome", &self.syndrome())
            .field("qp_num", &self.qp_num())
            .field("wqe_counter", &self.wqe_counter())
            .finish_non_exhaustive()
    }
}
