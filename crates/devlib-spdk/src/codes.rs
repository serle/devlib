//! The failure codes of SPDK's entries: the host's error numbers, which an entry answers
//! negated.
//!
//! An entry that fails with no reason (a null pointer, a bare -1, all bits set) fails with
//! `FAILED`, which is no number.

use core::num::NonZeroI32;

pub use devlib::errno::*;

/// `ENOTSUP`, 95: the name SPDK and DPDK give the number Linux also calls `EOPNOTSUPP`.
pub const ENOTSUP: NonZeroI32 = EOPNOTSUPP;
