//! A queue pair's send queue, posted to directly: [`Sq`].

use core::ffi::c_int;
use core::fmt;
use core::num::NonZeroU64;

use devlib::One;
use devlib_ibverbs::abi::ibv_qp;
use devlib_ibverbs::{CardBuffer, Granted, Mr, Qp};
use worldports::{Env, Site, World};

use crate::abi::{mlx5_cqe_opcode, mlx5dv_qp};
use crate::catalogue::{Bound, mlx5dv_init_obj, post};
use crate::cqe::Cqe;
use crate::length::MsgLen;
use crate::region::{LocalError, Region};
use crate::sq_ring::SqRing;
use crate::wqe::{Body, Wqe};

/// A connected pair's send queue, written by the program itself: no library call is made for a
/// request.
///
/// [`attach`](crate::attach) makes it, with the [`Cq`](crate::Cq) its completions come to. It
/// owns the pair, which is destroyed when it is dropped, and has no way back to verbs' own
/// posting, which keeps a count of its own.
///
/// It is the one writer of the queue, so it can move to another thread and is not shared.
pub struct Sq<W: World> {
    ring: SqRing,
    /// The pair as its calls are made on it.
    raw: *mut ibv_qp,
    max_inline: usize,
    max_msg: MsgLen,
    /// The world the calls are made in.
    lib: Bound<W, One<mlx5dv_init_obj>>,
    /// Destroyed last: the ring is its memory.
    qp: Qp<W>,
}

// SAFETY: the ring's pointers are to the pair's own queue and registers, which any thread may
// write, and this is their only writer; they live as long as the pair it owns.
unsafe impl<W: World> Send for Sq<W> {}

impl<W: World> Sq<W> {
    /// The queue of `qp` that `at` says where is.
    ///
    /// # Safety
    ///
    /// `at` is `mlx5dv_init_obj`'s answer for `qp`, and as [`SqRing::new`] asks.
    pub(crate) unsafe fn new(
        lib: Bound<W, One<mlx5dv_init_obj>>,
        qp: Qp<W>,
        at: &mlx5dv_qp,
        max_msg: MsgLen,
    ) -> Self {
        Self {
            // SAFETY: the caller's contract; the value owns the pair.
            ring: unsafe { SqRing::new(at, qp.qp_num()) },
            raw: qp.as_ptr(),
            max_inline: qp.cap().max_inline_data as usize,
            max_msg,
            lib,
            qp,
        }
    }

    /// Posts one request and rings the card for it: plain stores, and no library call.
    ///
    /// Told to the world as `mlx5dv.post`, made on the pair as verbs' `post_send` is. A test
    /// may refuse it with `ENOMEM`, and the answer is [`PostError::Full`].
    ///
    /// Posting does not wait, and frees no room: [`retire`](Self::retire) does.
    ///
    /// # Errors
    ///
    /// Each writes nothing and rings nothing. [`PostError::Full`]: the queue has no room for the
    /// request. [`PostError::InlineTooLong`]: it copies more than the pair was made for.
    /// [`PostError::AtomicLength`]: an atomic's [`Local`](crate::Local) is not 8 bytes.
    ///
    /// # Safety
    ///
    /// - The memory behind the request's `Local` stays registered and mapped until the card is
    ///   done with it, and meanwhile nothing writes it, nor reads what the card may be writing.
    ///   The borrow ends when this returns; the card goes on. It is done once the request's
    ///   completion, or a later one of this queue, was polled; once `ibv_modify_qp` moved the
    ///   pair to the error state and the failures were polled; or once this value is dropped.
    /// - A [`Remote`](crate::Remote) names memory the peer registered with the access the
    ///   request needs, and lets this side reach.
    /// - Every request posted on the pair through verbs (`post_send`) had completed when it was
    ///   attached, and none was posted so since.
    ///
    /// A key outlives its registration: a request in the queue whose registration is gone runs
    /// against whatever was registered next under that key, and says it succeeded.
    #[inline(always)]
    #[track_caller]
    pub unsafe fn post(&mut self, wqe: &Wqe<'_>) -> Result<(), PostError> {
        self.check(wqe)?;
        // SAFETY: the ring is the pair's own, and the rest is the caller's contract.
        answered(unsafe { self.lib.post(self.raw, &mut self.ring, wqe) })
    }

    /// Copies each request of up to 256 bytes into the card's register from now on, so that the
    /// card does not read it from memory: `BlueFlame`, which is how verbs rings for a single
    /// request. Until then the card is rung with 8 bytes and reads the request itself, and a
    /// short message takes about half a microsecond longer.
    ///
    /// Returns whether the register takes such a copy. Where it does not (the variable
    /// `MLX5_SHUT_UP_BF`, or the one register of a context that has no halves), nothing changes.
    ///
    /// # Safety
    ///
    /// The pair's register is its own, or no other pair that shares it is posted to while a post
    /// here runs. A register is shared silently: libmlx5 gives the first four pairs of a context
    /// one each, unless `MLX5_TOTAL_UUARS` or `MLX5_NUM_LOW_LAT_UUARS` is set, and later ones
    /// share. A pair whose device was opened for it alone has its own. Two threads' copies in
    /// one register would be run as a mixture of both requests.
    pub unsafe fn push_requests(&mut self) -> bool {
        let off = self.lib.world().env().var_os("MLX5_SHUT_UP_BF");
        if off.is_some_and(|off| off != "0") {
            return false;
        }
        // SAFETY: the caller's contract; libmlx5 maps the register write-combining unless that
        // variable says otherwise.
        unsafe { self.ring.push() }
    }

    /// The queue seen through `site`, for one labelled post.
    #[inline(always)]
    pub fn at(&mut self, site: Site<post>) -> AtSq<'_, W> {
        AtSq { sq: self, site }
    }

    /// Refuses what the card would answer with a failed pair.
    #[inline(always)]
    fn check(&self, wqe: &Wqe<'_>) -> Result<(), PostError> {
        match wqe.body {
            Body::Inline(data) if data.len() > self.max_inline => Err(PostError::InlineTooLong {
                len: data.len(),
                max: self.max_inline,
            }),
            Body::Registered(local) if wqe.operands.is_some() && local.len() != MsgLen::ATOMIC => {
                Err(PostError::AtomicLength(local.len()))
            }
            _ => Ok(()),
        }
    }

    /// Gives back the room of the request `cqe` is of, and of every one posted before it.
    ///
    /// A completion of another pair's, or one given before, changes nothing.
    #[inline]
    pub fn retire(&mut self, cqe: &Cqe<'_>) {
        let of_a_send = matches!(
            cqe.opcode(),
            mlx5_cqe_opcode::REQ | mlx5_cqe_opcode::REQ_ERR
        );
        if of_a_send && cqe.qp_num() == self.ring.qp_num() {
            self.ring.retire(cqe.wqe_counter());
        }
    }

    /// A registration of the pair's protection domain, as this queue's requests name it.
    ///
    /// # Errors
    ///
    /// [`LocalError::OtherDomain`].
    pub fn region<'r, A: Granted>(&self, mr: &'r Mr<W, A>) -> Result<Region<'r>, LocalError> {
        if mr.pd().as_non_null() != self.qp.pd().as_non_null() {
            return Err(LocalError::OtherDomain);
        }
        Ok(Region::new(mr.iova(), mr.len(), mr.lkey(), self.max_msg))
    }

    /// A part of registered memory ([`CardBuffer`]), as this queue's requests name it.
    ///
    /// # Errors
    ///
    /// [`LocalError::OtherDomain`], and [`LocalError::Empty`] for a part of no bytes.
    pub fn part<'r>(&self, part: &'r impl CardBuffer) -> Result<Region<'r>, LocalError> {
        if part.pd() != self.qp.pd().as_non_null().as_ptr() {
            return Err(LocalError::OtherDomain);
        }
        let sge = part.sge();
        let len = NonZeroU64::new(u64::from(sge.length)).ok_or(LocalError::Empty)?;
        Ok(Region::new(sge.addr, len, sge.lkey, self.max_msg))
    }

    /// How many blocks of 64 bytes are free. A request takes one, or more where it copies over
    /// 44 bytes (28 with a [`Remote`](crate::Remote)), and sixteen at most.
    #[inline]
    #[must_use]
    pub fn room(&self) -> u32 {
        self.ring.room()
    }

    /// The most bytes a request may copy.
    #[inline]
    #[must_use]
    pub fn max_inline(&self) -> usize {
        self.max_inline
    }

    /// The longest message the pair's port carries.
    #[inline]
    #[must_use]
    pub fn max_msg(&self) -> MsgLen {
        self.max_msg
    }

    /// The pair, for what is not sending: its receives, which stay verbs' own, its state
    /// (`ibv_query_qp`), and the move to the error state (`ibv_modify_qp`).
    #[must_use]
    pub fn qp(&self) -> &Qp<W> {
        &self.qp
    }
}

impl<W: World> fmt::Debug for Sq<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sq")
            .field("qp", &self.qp)
            .field("room", &self.room())
            .finish_non_exhaustive()
    }
}

/// A send queue seen through one site: it makes one post.
pub struct AtSq<'q, W: World> {
    sq: &'q mut Sq<W>,
    site: Site<post>,
}

impl<W: World> AtSq<'_, W> {
    /// [`Sq::post`], labelled.
    ///
    /// # Errors
    ///
    /// As `Sq::post`.
    ///
    /// # Safety
    ///
    /// As `Sq::post`.
    #[inline(always)]
    #[track_caller]
    pub unsafe fn post(self, wqe: &Wqe<'_>) -> Result<(), PostError> {
        let Self { sq, site } = self;
        sq.check(wqe)?;
        // SAFETY: the ring is the pair's own, and the rest is the caller's contract.
        answered(unsafe { sq.lib.at(site).post(sq.raw, &mut sq.ring, wqe) })
    }
}

impl<W: World> fmt::Debug for AtSq<'_, W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AtSq").field("site", &self.site).finish()
    }
}

/// What the entry answered: `ENOMEM` is its one failure.
#[inline(always)]
fn answered(code: c_int) -> Result<(), PostError> {
    if code == 0 {
        Ok(())
    } else {
        Err(PostError::Full)
    }
}

/// Why a request was not posted. Nothing was written, and the caller still holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PostError {
    /// The queue has no room for it: poll, [`retire`](Sq::retire), and post again.
    #[error("the send queue has no room for the request")]
    Full,
    /// It copies more than the pair was made for (`ibv_qp_cap::max_inline_data`).
    #[error("{len} bytes to copy: the pair was made for at most {max}")]
    InlineTooLong {
        /// How many bytes it copies.
        len: usize,
        /// What the pair was made for.
        max: usize,
    },
    /// An atomic's [`Local`](crate::Local) is not [`MsgLen::ATOMIC`] long.
    #[error("an atomic's answer is 8 bytes, not {}", .0.get())]
    AtomicLength(MsgLen),
}
