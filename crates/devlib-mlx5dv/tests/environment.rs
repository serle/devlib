//! What the process' environment makes of libmlx5's queues: pairs that want signed requests and
//! completions of 128 bytes are refused, and a register mapped for single stores is not
//! copied into; and a forked child is refused before any call.
//!
//! libmlx5 reads its variables when it makes a queue, so each case runs in a process of its
//! own: this test starts itself again. Where a library, a ConnectX or a RoCE v2 address is
//! absent, it says so and passes.

mod common;

use std::process::Command;

use common::{Link, Rig};
use devlib::test_util::Watch;
use devlib_mlx5dv::{self as mlx5dv, AttachError, mlx5dv_init_obj};
use worldports::Call;
use worldports_host::{Host, observed};

/// Names the case a started process runs.
const CASE: &str = "DEVLIB_MLX5DV_CASE";

/// Runs `test` in a process of its own with `set` in its environment, unless this is one.
/// Whether this is one.
fn inside(test: &str, set: &[(&str, &str)]) -> bool {
    if std::env::var_os(CASE).is_some_and(|case| case == *test) {
        return true;
    }
    let status = Command::new(std::env::current_exe().expect("this test"))
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(CASE, test)
        .envs(set.iter().copied())
        .status()
        .expect("it starts");
    assert!(status.success(), "{test} in a process of its own: {status}");
    false
}

/// Why a connected pair is refused in this process.
fn why() -> Option<AttachError> {
    let rig = Rig::open(&Host)?;
    let Link { near, .. } = rig.link(|_| {});
    let refused = mlx5dv::attach(&rig.direct, &rig.verbs, near.0, near.1);
    let (why, qp, cq) = refused.expect_err("refused").into_parts();
    // The pair before the queue, as the reason says.
    drop(qp);
    drop(cq);
    Some(why)
}

#[test]
fn pairs_that_want_signed_requests_are_refused() {
    if inside(
        "pairs_that_want_signed_requests_are_refused",
        &[("MLX5_QP_SIGNATURE", "1")],
    ) && let Some(why) = why()
    {
        assert!(matches!(why, AttachError::SignedRequests), "{why}");
    }
}

#[test]
fn completions_of_128_bytes_are_refused() {
    if inside(
        "completions_of_128_bytes_are_refused",
        &[("MLX5_CQE_SIZE", "128")],
    ) && let Some(why) = why()
    {
        assert!(matches!(why, AttachError::CqeSize(128)), "{why}");
    }
}

#[test]
fn a_register_mapped_for_single_stores_takes_no_whole_request() {
    if !inside(
        "a_register_mapped_for_single_stores_takes_no_whole_request",
        &[("MLX5_SHUT_UP_BF", "1")],
    ) {
        return;
    }
    let Some(rig) = Rig::open(&Host) else { return };
    let Link { near, .. } = rig.link(|_| {});
    let (mut sq, _cq) = mlx5dv::attach(&rig.direct, &rig.verbs, near.0, near.1).expect("attaches");
    // SAFETY: the context has two pairs, so each has a register of its own.
    assert!(!unsafe { sq.push_requests() });
}

#[test]
fn a_forked_child_is_refused_before_any_call() {
    if !inside("a_forked_child_is_refused_before_any_call", &[]) {
        return;
    }
    let watch = Watch::family("mlx5dv");
    let w = observed! { observer: watch.clone() };
    let Some(rig) = Rig::open(&w) else { return };
    let Link { near, .. } = rig.link(|_| {});
    let asked = watch.of(mlx5dv_init_obj::ENTRY).entered;
    // SAFETY: the process runs this one test; the child only asks and leaves.
    let child = unsafe { libc::fork() };
    assert!(child >= 0, "fork");
    if child == 0 {
        let refused = mlx5dv::attach(&rig.direct, &rig.verbs, near.0, near.1);
        let right = match &refused {
            Err(e) => matches!(
                e.error(),
                AttachError::Os { source, .. } if source.raw_os_error() == Some(libc::EPERM)
            ),
            Ok(_) => false,
        };
        let silent = watch.of(mlx5dv_init_obj::ENTRY).entered == asked;
        // SAFETY: the child ends here and runs no destructor of the parent's queues.
        unsafe { libc::_exit(i32::from(!(right && silent))) };
    }
    let mut status = 0;
    // SAFETY: the child is this process', and `status` is valid for the write.
    let waited = unsafe { libc::waitpid(child, &raw mut status, 0) };
    assert_eq!(
        (waited, status),
        (child, 0),
        "the child was not refused as it should be"
    );
    // The parent's own still attaches.
    mlx5dv::attach(&rig.direct, &rig.verbs, near.0, near.1).expect("attaches");
}
