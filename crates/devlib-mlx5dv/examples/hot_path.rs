//! The calls a program's hot path makes, each in a function of its own, for
//! `tests/codegen.rs`, which reads what they compile to.

use devlib_mlx5dv::{Arm, Cq, Local, PostError, Remote, Sq, Wqe};
use worldports_host::Host;

/// Writes 32 bytes the request carries.
///
/// # Errors
///
/// As [`Sq::post`].
///
/// # Safety
///
/// As [`Sq::post`].
#[inline(never)]
#[unsafe(no_mangle)]
pub unsafe fn hot_write_inline(
    sq: &mut Sq<Host>,
    order: &[u8; 32],
    to: Remote,
) -> Result<(), PostError> {
    // SAFETY: the caller's contract.
    unsafe { sq.post(&Wqe::rdma_write_inline(order, to).signalled()) }
}

/// Writes registered memory.
///
/// # Errors
///
/// As [`Sq::post`].
///
/// # Safety
///
/// As [`Sq::post`].
#[inline(never)]
#[unsafe(no_mangle)]
pub unsafe fn hot_write(sq: &mut Sq<Host>, from: Local<'_>, to: Remote) -> Result<(), PostError> {
    // SAFETY: the caller's contract.
    unsafe { sq.post(&Wqe::rdma_write(from, to).signalled()) }
}

/// Adds to the peer's word.
///
/// # Errors
///
/// As [`Sq::post`].
///
/// # Safety
///
/// As [`Sq::post`].
#[inline(never)]
#[unsafe(no_mangle)]
pub unsafe fn hot_atomic(sq: &mut Sq<Host>, old: Local<'_>, to: Remote) -> Result<(), PostError> {
    // SAFETY: the caller's contract.
    unsafe { sq.post(&Wqe::atomic_fa(old, to, 1)) }
}

/// Takes one completion, if there is one, and says whether its request succeeded.
#[inline(never)]
#[unsafe(no_mangle)]
pub fn hot_poll(sq: &mut Sq<Host>, cq: &mut Cq<Host>) -> Option<bool> {
    let done = cq.poll()?;
    sq.retire(&done);
    Some(done.syndrome().is_none())
}

/// Asks for an event.
#[inline(never)]
#[unsafe(no_mangle)]
pub fn hot_arm(cq: &mut Cq<Host>) {
    cq.arm(Arm::Next);
}
