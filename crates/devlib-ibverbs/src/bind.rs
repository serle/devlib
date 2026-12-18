//! A window bound and invalidated through a [`Completions`]: the part a bind names
//! ([`Windowed`]), [`post_bind`](Completions::post_bind) and
//! [`post_invalidate`](Completions::post_invalidate).

use core::ptr;

use devlib::Binds;
use devlib::lease::SubmitError;
use worldports::{Booked, World};

use crate::abi;
use crate::catalogue::{Bound, post_send};
use crate::completions::{Completions, EINVAL, UNSWEPT};
use crate::mw::Mw;
use crate::provider::WINDOW_TAG_BITS;
use crate::qp::Qp;

/// The bits of a window's key the device chose; the rest are the program's tag.
const INDEX: u32 = u32::MAX << WINDOW_TAG_BITS;

/// Registered memory a window can be bound to: the posting seam's part for a bind
/// ([`Booked`]).
///
/// [`post_bind`](Completions::post_bind) checks the part's domain against the pair's, marks it
/// posted before the library is called, and unmarks a part the library refuses.
///
/// # Safety
///
/// [`Booked`]'s contract, and: what [`bind_info`](Self::bind_info) answers names a live
/// registration of the domain [`pd`](Self::pd) answers, and a range inside it that the value
/// owns and that stays registered for as long as the value lives, or is leaked.
pub unsafe trait Windowed: Booked {
    /// What the window opens to a peer: the registration (made with `MW_BIND`), the range of
    /// it, and the peer's rights (`REMOTE_WRITE`, `REMOTE_READ`, `REMOTE_ATOMIC`).
    fn bind_info(&self) -> abi::ibv_mw_bind_info;

    /// The protection domain the registration is in: the part's parent.
    fn pd(&self) -> *mut abi::ibv_pd;
}

impl<W: World, T, const N: usize> Completions<W, T, N> {
    /// Binds `window` to `lent`'s range under `key` (`BIND_MW`): once it completes, a peer that
    /// has the key reaches the range. Send the key on the same pair, after this call: the card
    /// runs the two in order, so no peer holds a key that is not bound yet.
    ///
    /// `key` is [`inc_rkey`](crate::inc_rkey) of the last key this window's index was bound
    /// under, which the program keeps: a window allocated again may come back with any tag.
    ///
    /// **The bind's completion ends only the request, not the peer's reach.** With a record of
    /// `SUCCESS` the part comes back from [`next`](Self::next) still marked posted, and the
    /// range is the peer's until the window's end: a receive whose record names the key
    /// ([`Completion::invalidated`](crate::Completion::invalidated)), a
    /// [`post_invalidate`](Self::post_invalidate) that completes with `SUCCESS`, or
    /// [`Mw::dealloc`]. With any other record the window was never bound.
    ///
    /// No pair's destroy is a word for a bind ([`destroy`](Self::destroy)): after one, free the
    /// window.
    ///
    /// # Errors
    ///
    /// As [`send`](Self::send), and `EINVAL` with no call made where the window is in another
    /// domain than the pair's, or `key` is another window's.
    ///
    /// # Safety
    ///
    /// `ops` was read for the device the queue is on. A part handed back with a record of
    /// `SUCCESS` is neither dropped, read nor written before the window's end.
    #[track_caller]
    pub unsafe fn post_bind<L>(
        &self,
        ops: &Bound<W, L>,
        qp: &Qp<W>,
        window: &Mw<W>,
        key: u32,
        lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<post_send>,
        T: Windowed,
    {
        let pd = qp.pd().as_non_null();
        let ours = self.completes_sends_of(qp)
            && lent.pd() == pd.as_ptr()
            && window.pd().as_non_null() == pd
            && key & INDEX == window.rkey() & INDEX;
        if !ours {
            return Err(SubmitError::Refused { code: EINVAL, lent });
        }
        let mut wr = abi::ibv_send_wr {
            opcode: abi::ibv_wr_opcode::BIND_MW,
            send_flags: abi::ibv_send_flags::SIGNALED.bits(),
            ..Default::default()
        };
        wr.bind_mw = abi::ibv_send_wr_bind_mw {
            mw: window.as_ptr(),
            rkey: key,
            bind_info: lent.bind_info(),
        };
        let door = self.door.borrow();
        let lease = door.lend_booked(lent)?;
        self.pairs[lease.slot()].set(qp.qp_num() | UNSWEPT);
        wr.wr_id = door.key(&lease);
        let mut bad = ptr::null_mut();
        // SAFETY: the pair is live and of the table's device; the request is one link, valid
        // for the read; the window is live, and the registration is the lease's part's.
        let code = unsafe { ops.post_send(qp.as_ptr(), &raw mut wr, &raw mut bad) };
        door.settle_booked(lease, code)
    }

    /// Invalidates `key` (`LOCAL_INV`): once it completes with `SUCCESS`, no peer reaches what
    /// was bound under it, and a request of a peer's that names it fails at the peer. `token` is
    /// held until the completion hands it back.
    ///
    /// It is a revoke, not the usual end: a key the peer has just invalidated itself is bound no
    /// longer, and naming it moves the pair to the error state. A record of any status but
    /// `SUCCESS` says nothing of the window: free it ([`Mw::dealloc`]).
    ///
    /// # Errors
    ///
    /// As [`send`](Self::send); there is no domain to check.
    ///
    /// # Safety
    ///
    /// `ops` was read for the device the queue is on.
    #[track_caller]
    pub unsafe fn post_invalidate<L>(
        &self,
        ops: &Bound<W, L>,
        qp: &Qp<W>,
        key: u32,
        token: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<post_send>,
    {
        let mut wr = abi::ibv_send_wr {
            opcode: abi::ibv_wr_opcode::LOCAL_INV,
            // `invalidate_rkey`, which shares the word with `imm_data`, in host order.
            imm_data: key,
            ..Default::default()
        };
        // SAFETY: the table is the device's, by this function's contract, and the request names
        // no memory.
        unsafe { self.post_send(ops, qp, &mut wr, token) }
    }
}
