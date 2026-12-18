//! Taking a pair's send queue and its completion queue over from verbs: [`attach`].

use core::ffi::c_int;
use core::fmt;
use core::ptr;
use std::io;

use devlib::Binds;
use devlib::errno::EPERM;
use devlib_ibverbs as verbs;
use devlib_ibverbs::abi::{
    ibv_port_attr, ibv_qp_attr, ibv_qp_attr_mask, ibv_qp_init_attr, ibv_qp_state, ibv_qp_type,
};
use devlib_ibverbs::{Qp, ibv_query_port, ibv_query_qp};
use worldports::{Call, Env, World};

use crate::abi::{mlx5dv_cq, mlx5dv_obj, mlx5dv_obj_type, mlx5dv_qp};
use crate::catalogue::{Bound, mlx5dv_init_obj, mlx5dv_is_supported};
use crate::cq::Cq;
use crate::cq_ring::CqRing;
use crate::length::MsgLen;
use crate::sq::Sq;
use crate::sq_ring::MAX_BLOCKS;

/// How many bytes a completion read here is.
const CQE_SIZE: u32 = 64;

/// The variable that makes libmlx5 create pairs whose every request is signed.
const SIGNED: &str = "MLX5_QP_SIGNATURE";

/// Takes a connected pair's send queue, and the completion queue of its sends, over from verbs.
///
/// Both are given by value, so nothing else posts or polls: `qp` is a reliable connection ready
/// to send, with no request of its own outstanding; `cq` is its send queue's, serves no other
/// queue, and its channel, if it has one, has delivered no event. The pair's receives are not
/// touched: they go on through verbs, on their own completion queue ([`Sq::qp`]).
///
/// Give the completion queue a place for every block of the send queue. A pair that fails
/// writes a completion for each request left, signalled or not, and a queue that overflows is
/// never written again.
///
/// The library is asked where the queues are, and afterwards called no more until the pair is
/// destroyed.
///
/// # Errors
///
/// [`NotAttached`], with both queues back: they are as they were, for verbs to use, except the
/// completion queue after [`AttachError::CqeSize`].
pub fn attach<W, L, V>(
    lib: &Bound<W, L>,
    verbs: &verbs::Bound<W, V>,
    qp: Qp<W>,
    cq: verbs::Cq<W>,
) -> Result<(Sq<W>, Cq<W>), NotAttached<W>>
where
    W: World,
    L: Binds<mlx5dv_is_supported> + Binds<mlx5dv_init_obj>,
    V: Binds<ibv_query_qp> + Binds<ibv_query_port>,
{
    let (max_msg, sends, done) = match taken(lib, verbs, &qp, &cq) {
        Ok(taken) => taken,
        Err(source) => return Err(NotAttached { source, qp, cq }),
    };
    // SAFETY: `sends` is the library's answer for `qp`, which the value owns; its length was
    // checked; nothing else posts to it, by value here and by `Sq::post`'s contract.
    let sq = unsafe { Sq::new(lib.only::<mlx5dv_init_obj>(), qp, &sends, max_msg) };
    Ok((sq, Cq::new(lib.only::<mlx5dv_init_obj>(), cq, done)))
}

/// Everything [`attach`] asks and checks, in an order that leaves both queues verbs' own for as
/// long as it can: asking where the completion queue is marks it as the program's.
fn taken<W, L, V>(
    lib: &Bound<W, L>,
    verbs: &verbs::Bound<W, V>,
    qp: &Qp<W>,
    cq: &verbs::Cq<W>,
) -> Result<(MsgLen, mlx5dv_qp, CqRing), AttachError>
where
    W: World,
    L: Binds<mlx5dv_is_supported> + Binds<mlx5dv_init_obj>,
    V: Binds<ibv_query_qp> + Binds<ibv_query_port>,
{
    if !cq.creator().is_current(lib.world()) {
        return Err(AttachError::Os {
            entry: mlx5dv_init_obj::ENTRY,
            source: io::Error::from_raw_os_error(EPERM.get()),
        });
    }
    if lib.world().env().var_os(SIGNED).is_some() {
        return Err(AttachError::SignedRequests);
    }
    let context = cq.context();
    // SAFETY: the context is open (the queue holds a count of it); the projection is inside it.
    let device = unsafe { &raw const (*context.as_ptr()).device };
    // SAFETY: as above.
    let device = unsafe { device.read() };
    // SAFETY: an open context's device.
    if !unsafe { lib.mlx5dv_is_supported(device) } {
        return Err(AttachError::NotMlx5);
    }
    whose(qp, cq)?;
    let max_msg = port_carries(verbs, qp)?;

    let mut sends = mlx5dv_qp::default();
    let mut asked = mlx5dv_obj::default();
    asked.qp.r#in = qp.as_ptr();
    asked.qp.out = &raw mut sends;
    ask(lib, &mut asked, mlx5dv_obj_type::QP)?;
    let blocks = sends.sq.wqe_cnt;
    if !blocks.is_power_of_two() || blocks > MAX_BLOCKS {
        return Err(AttachError::SqLength(blocks));
    }

    // Last: from here the library leaves the completion queue to the program.
    let mut done = mlx5dv_cq::default();
    let mut asked = mlx5dv_obj::default();
    asked.cq.r#in = cq.as_ptr();
    asked.cq.out = &raw mut done;
    ask(lib, &mut asked, mlx5dv_obj_type::CQ)?;
    if done.cqe_size != CQE_SIZE {
        return Err(AttachError::CqeSize(done.cqe_size));
    }
    if !done.cqe_cnt.is_power_of_two() {
        return Err(AttachError::CqLength(done.cqe_cnt));
    }
    // SAFETY: the library's answer for a live queue, whose count goes beside the ring into one
    // value; its size and length were checked; it is held by nothing but that count and the
    // pair.
    let ring = unsafe { CqRing::new(&done) }.ok_or(AttachError::CqLength(0))?;
    Ok((max_msg, sends, ring))
}

/// Checks that the pair is a reliable connection, and the queue its sends' alone.
fn whose<W: World>(qp: &Qp<W>, cq: &verbs::Cq<W>) -> Result<(), AttachError> {
    if qp.qp_type() != ibv_qp_type::RC {
        return Err(AttachError::NotConnection(qp.qp_type()));
    }
    if qp.send_cq().as_ptr() != cq.as_ptr() {
        return Err(AttachError::NotSendCq);
    }
    // The pair's count and this one: any other is another queue's, or someone who polls.
    if qp.recv_cq().as_ptr() == cq.as_ptr() || cq.counts() != 2 {
        return Err(AttachError::SharedCq);
    }
    // The library grants one less than the power of two it makes.
    let entries = cq.cqe().saturating_add(1);
    if !entries.is_power_of_two() {
        return Err(AttachError::CqLength(entries));
    }
    Ok(())
}

/// The longest message the pair's port carries, for a pair that is ready to send.
fn port_carries<W, V>(verbs: &verbs::Bound<W, V>, qp: &Qp<W>) -> Result<MsgLen, AttachError>
where
    W: World,
    V: Binds<ibv_query_qp> + Binds<ibv_query_port>,
{
    let (mut attr, mut init) = (ibv_qp_attr::default(), ibv_qp_init_attr::default());
    let mask = ibv_qp_attr_mask::STATE | ibv_qp_attr_mask::PORT;
    let (to, with) = (&raw mut attr, &raw mut init);
    // SAFETY: the pair is live; both structures are valid for the writes.
    let code = unsafe { verbs.ibv_query_qp(qp.as_ptr(), to, mask.bits().cast_signed(), with) };
    answered(ibv_query_qp::ENTRY, code)?;
    if attr.qp_state != ibv_qp_state::RTS {
        return Err(AttachError::NotReady(attr.qp_state));
    }
    let context = qp.pd().device().context().as_ptr();
    let mut port = ibv_port_attr::default();
    // SAFETY: the context is open; the function writes the structure's leading part, and the
    // whole of one is there.
    let code =
        unsafe { verbs.ibv_query_port(context, attr.port_num, ptr::from_mut(&mut port).cast()) };
    answered(ibv_query_port::ENTRY, code)?;
    let carried = port.max_msg_sz.min(MsgLen::MAX.get());
    MsgLen::new(carried).ok_or(AttachError::NoMessages)
}

/// Asks the library where an object's queues are.
fn ask<W, L>(
    lib: &Bound<W, L>,
    asked: &mut mlx5dv_obj,
    kind: mlx5dv_obj_type,
) -> Result<(), AttachError>
where
    W: World,
    L: Binds<mlx5dv_init_obj>,
{
    // SAFETY: the object named is live, and its answer is valid for the write, both the
    // caller's own.
    let code = unsafe { lib.mlx5dv_init_obj(ptr::from_mut(asked), u64::from(kind.bits())) };
    answered(mlx5dv_init_obj::ENTRY, code)
}

/// The error of a call that answered `code`.
fn answered(entry: &'static str, code: c_int) -> Result<(), AttachError> {
    if code == 0 {
        Ok(())
    } else {
        Err(AttachError::Os {
            entry,
            source: io::Error::from_raw_os_error(code),
        })
    }
}

/// Why a pair was not attached.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AttachError {
    /// The device is no ConnectX, or another libmlx5 drives it.
    #[error("the device is not driven by this libmlx5")]
    NotMlx5,
    /// `MLX5_QP_SIGNATURE` is set: libmlx5 then makes pairs that want every request signed, and
    /// the card refuses the rest.
    #[error("{SIGNED} is set: the card would refuse every request that is not signed")]
    SignedRequests,
    /// The pair is of another transport.
    #[error("a pair of type {0:?}: only a reliable connection is driven")]
    NotConnection(ibv_qp_type),
    /// The pair is not ready to send: connect it first.
    #[error("the pair is in state {0:?}, not ready to send")]
    NotReady(ibv_qp_state),
    /// The completion queue is not the one the pair's sends complete to.
    #[error("the completion queue is not the pair's send queue's")]
    NotSendCq,
    /// The completion queue is also the pair's receives', another pair's, or held by someone
    /// else who may poll it.
    #[error("the completion queue serves more than the pair's sends")]
    SharedCq,
    /// The send queue's length in blocks is no power of two, or over 32768.
    #[error("a send queue of {0} blocks: a power of two up to 32768 is driven")]
    SqLength(u32),
    /// The completion queue's length is no power of two.
    #[error("a completion queue of {0}: only a power of two is driven")]
    CqLength(u32),
    /// The completions are not of 64 bytes (`MLX5_CQE_SIZE` is set).
    ///
    /// The library has left the queue to the program by now and no longer removes a destroyed
    /// pair's completions from it: drop it after the pair, and make another.
    #[error("completions of {0} bytes: only 64 are read; drop this queue after its pair")]
    CqeSize(u32),
    /// The port answered that it carries no message.
    #[error("the port carries no message")]
    NoMessages,
    /// The library's failure, or `EPERM` in a process that did not make the queues, where no
    /// call is made.
    #[error("{entry} failed")]
    Os {
        /// The entry that was, or would have been, called.
        entry: &'static str,
        /// Why.
        source: io::Error,
    },
}

/// An [`attach`] that failed: both queues come back.
#[derive(thiserror::Error)]
#[error("{source}")]
pub struct NotAttached<W: World> {
    source: AttachError,
    qp: Qp<W>,
    cq: verbs::Cq<W>,
}

impl<W: World> NotAttached<W> {
    /// Why it failed.
    #[must_use]
    pub fn error(&self) -> &AttachError {
        &self.source
    }

    /// Why, the pair, and the completion queue.
    #[must_use]
    pub fn into_parts(self) -> (AttachError, Qp<W>, verbs::Cq<W>) {
        (self.source, self.qp, self.cq)
    }
}

impl<W: World> fmt::Debug for NotAttached<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotAttached")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// Drops both queues.
impl<W: World> From<NotAttached<W>> for AttachError {
    fn from(e: NotAttached<W>) -> Self {
        e.source
    }
}
