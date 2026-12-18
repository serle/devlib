//! The library's fork switch on the real library: `ibv_fork_init` and what
//! `ibv_is_fork_initialized` answers before and after it.
//!
//! The switch is the process's, set once and never unset, so this file has one test and
//! opens no device. Where the library is absent, the test says so and passes.

use devlib::LoadError;
use devlib::test_util::{Seen, Watch, absent};
use devlib_ibverbs::abi::ibv_fork_status as status;
use devlib_ibverbs::{ibv_fork_init, ibv_is_fork_initialized};
use worldports::Call;
use worldports_host::observed;

/// The switch and its reader.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:fork" = devlib::Version::node("IBVERBS_1.13")))]
struct Fork {
    ibv_fork_init: _,
    ibv_is_fork_initialized: _,
}

#[test]
fn the_fork_switch_is_set_once_and_read_back() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let verbs = match Fork::resolve(&w) {
        Ok(verbs) => verbs,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libibverbs.so.1 is not installed");
        }
        Err(LoadError::DriverTooOld { .. }) => {
            return absent("the library is older than IBVERBS_1.13");
        }
        Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
    };
    // SAFETY: (each call) the functions take nothing; nothing of the library ran before.
    let before = unsafe { verbs.ibv_is_fork_initialized() };
    // A kernel that copies pinned pages at fork needs no switch, and says so before and after.
    assert!(
        matches!(before, status::DISABLED | status::UNNEEDED),
        "{before:?}"
    );

    // Refused, the switch is not set.
    watch.refuse_next(ibv_fork_init::ENTRY, "ENOMEM");
    // SAFETY: as above; the call is refused.
    assert_eq!(unsafe { verbs.ibv_fork_init() }, libc::ENOMEM);
    // SAFETY: as above.
    assert_eq!(unsafe { verbs.ibv_is_fork_initialized() }, before);

    // SAFETY: as above: no memory is registered yet.
    assert_eq!(unsafe { verbs.ibv_fork_init() }, 0);
    // SAFETY: as above.
    let after = unsafe { verbs.ibv_is_fork_initialized() };
    let expected = if before == status::UNNEEDED {
        status::UNNEEDED
    } else {
        status::ENABLED
    };
    assert_eq!(after, expected);
    // A second call is harmless.
    // SAFETY: as above.
    assert_eq!(unsafe { verbs.ibv_fork_init() }, 0);

    let init = watch.of(ibv_fork_init::ENTRY);
    assert_eq!(
        (init.entered, init.refused, init.succeeded),
        (3, 1, 2),
        "{init:?}"
    );
    let read = Seen {
        entered: 3,
        succeeded: 3,
        ..Seen::default()
    };
    assert_eq!(watch.of(ibv_is_fork_initialized::ENTRY), read);
}
