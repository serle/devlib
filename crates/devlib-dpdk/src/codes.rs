//! The failure codes of DPDK's entries: the host's error numbers, under the names DPDK's
//! documentation uses; and [`errno`], which reads the word DPDK leaves one in.

use core::ffi::c_int;
use core::num::NonZeroI32;

use devlib::LoadError;
pub use devlib::errno::*;
use worldports::World;

use crate::catalogue::per_lcore__rte_errno;

/// `ENOTSUP`, 95: the name DPDK gives the number Linux also calls `EOPNOTSUPP`.
pub const ENOTSUP: NonZeroI32 = EOPNOTSUPP;

/// The calling thread's `rte_errno`: why the last failed call of the environment, a pool,
/// memory or a dynamic field failed. It means something only straight after such a failure.
///
/// It finds the word on every call, so it is for a cold path; a loop keeps what
/// `per_lcore__rte_errno::resolve` answers.
///
/// # Errors
///
/// The library is not loaded in this world, or has no such word.
pub fn errno<W: World>(world: &W) -> Result<c_int, LoadError> {
    Ok(per_lcore__rte_errno::resolve(world)?.read())
}

#[cfg(test)]
mod tests {
    use core::ffi::c_int;
    use core::ptr::NonNull;

    use devlib::word::{ErrorWord, MinusOne};
    use worldports::Convention;

    use super::{EEXIST, ENOMEM};
    use crate::catalogue::per_lcore__rte_errno;

    #[test]
    fn a_convention_over_a_word_reads_and_writes_that_word() {
        let mut errno: c_int = ENOMEM.get();
        let word = NonNull::from(&mut errno);
        // SAFETY: the word is this test's own, and outlives the convention.
        let fails = unsafe { ErrorWord::<per_lcore__rte_errno, MinusOne>::over(word) };
        assert_eq!((fails.code(&-1), fails.code(&0)), (Some(ENOMEM), None));
        assert_eq!(fails.fail(EEXIST), -1);
        assert_eq!(fails.code(&-1), Some(EEXIST));
        assert!(format!("{fails:?}").contains("per_lcore__rte_errno"));
    }
}
