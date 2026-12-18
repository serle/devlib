//! A share of a range's IOVA map across a fork: the child's share touches no record (whose lock
//! a thread of the parent may have held at the fork), so it neither counts nor waits, a count
//! kept in the child is forgotten (its drop would unmap through the parent's container), and a
//! new share in the child is refused `Forked`.
//!
//! One software port (`net_null0`), no card. Where DPDK is absent, it says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

use common::{dpdk, start_eal};
use devlib::test_util::alone;
use devlib_dpdk::{ShareError, Unmapper};
use worldports_host::Host;

/// A range of no memory: a share records an address and a length, and maps nothing.
const AT: usize = 0x7e00_0000_0000;
const LEN: NonZeroUsize = NonZeroUsize::new(2 << 20).unwrap();

/// Set when a kept count is dropped.
static DROPPED: AtomicBool = AtomicBool::new(false);

/// A kept count whose drop is seen.
struct Seen;

impl Unmapper for Seen {}

impl Drop for Seen {
    fn drop(&mut self) {
        DROPPED.store(true, Ordering::Relaxed);
    }
}

#[test]
#[cfg_attr(miri, ignore = "forks")]
fn a_share_in_a_forked_child_touches_no_record() {
    let test = "a_share_in_a_forked_child_touches_no_record";
    if !alone(test) {
        return;
    }
    let Some(d) = dpdk(&Host) else { return };
    let eal = start_eal(&d, &["net_null0"]).expect("the EAL starts");
    let at = core::ptr::without_provenance::<u8>(AT);
    let share = Arc::new(eal.share(at, LEN).expect("a share"));
    let second = eal.share(at, LEN).expect("a second share");
    assert_eq!(share.sharers(), 2);

    // A thread takes the record's lock over and over, so the fork may well come while it is
    // held; the child must not care.
    let stop = Arc::new(AtomicBool::new(false));
    let (started_tx, started_rx) = mpsc::channel();
    let busy = {
        let (share, stop) = (Arc::clone(&share), Arc::clone(&stop));
        thread::spawn(move || {
            started_tx.send(()).expect("the test waits");
            let mut seen = 0_usize;
            while !stop.load(Ordering::Relaxed) {
                seen = seen.wrapping_add(share.sharers());
            }
            seen
        })
    };
    started_rx.recv().expect("the thread runs");

    for _ in 0..20 {
        // SAFETY: the child calls only the share's methods and its drop (getpid, pidfd_open and
        // statx: no lock) and leaves with `_exit`, running no destructor of the parent's.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork");
        if pid == 0 {
            // A hang here is the failure: the alarm ends the child.
            // SAFETY: a plain call.
            unsafe { libc::alarm(5) };
            let counted = second.sharers();
            second.keep(Seen);
            let dropped = DROPPED.load(Ordering::Relaxed);
            let shared = eal.share(at, LEN).err() == Some(ShareError::Forked);
            // SAFETY: a bitwise copy of the parent's share, dropped here and nowhere else in
            // this process, which ends at once.
            let copy = unsafe { core::ptr::read(&raw const second) };
            drop(copy);
            let code = i32::from(counted != 0 || dropped || !shared);
            // SAFETY: the child ends here, without unwinding into the harness.
            unsafe { libc::_exit(code) }
        }
        let mut status = 0;
        // SAFETY: `pid` is this process's child.
        assert_eq!(unsafe { libc::waitpid(pid, &raw mut status, 0) }, pid);
        assert!(
            libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
            "the child's share counted nothing, kept nothing to drop, and did not wait: \
             {status:#x}"
        );
    }
    stop.store(true, Ordering::Relaxed);
    busy.join().expect("the busy thread");
    assert_eq!(share.sharers(), 2, "the parent's record is as it was");
    drop(second);
    drop(share);
    eal.cleanup().expect("nothing holds the EAL");
}
