//! A completion queue with what was lent through it, owned: [`Completions`].
//!
//! libibverbs calls no function when a request ends. A request carries a number, `wr_id`,
//! and the device hands the number back in a record ([`ibv_wc`](abi::ibv_wc)) that the
//! program reads from the completion queue with `poll_cq`. So the library's own shape is the
//! polled one: a completion is a value.
//!
//! The memory a request names is the device's from the post until that record is read.
//! [`Completions`] holds that together: a post takes the registered memory by value and
//! keeps it in the custody table the value owns; `wr_id` is the lease's key; [`next`](
//! Completions::next) hands the memory back with its record, once.

use core::cell::{Cell, RefCell};
use core::ffi::c_int;
use core::mem::MaybeUninit;
use core::ptr;
use core::{fmt, mem};

use devlib::Binds;
use devlib::lease::{Completes, Door, Ended, Leases, Ledger, Polled, SubmitError, Yields};
use worldports::{Booked, World};

use crate::abi;
use crate::catalogue::{Bound, poll_cq, post_recv, post_send, post_srq_recv};
use crate::completion::Completion;
use crate::cq::Cq;
use crate::error::DestroyError;
use crate::mr::{Granted, Mr};
use crate::qp::Qp;
use crate::srq::Srq;

/// Registered memory that a request can name while its owner is moved about: the posting
/// seam's part for a verbs request ([`Booked`]).
///
/// [`recv`](Completions::recv) and [`send`](Completions::send) check the part's domain against
/// the pair's, mark it posted once their table holds it and before the library is called,
/// unmark a part the library refuses and hand it back, and hand a posted part back once, from
/// [`next`](Completions::next), with the device's record. A part still out when the value ends
/// is abandoned: dropped, or leaked where a pair may still reach it, still posted.
///
/// # Safety
///
/// [`Booked`]'s contract, and: what [`sge`](Self::sge) answers names memory that the value
/// owns, that is registered in the domain [`pd`](Self::pd) answers under the key it gives for
/// as long as the value lives, and that stays where it is when the value is moved.
pub unsafe trait CardBuffer: Booked {
    /// The piece of memory a request names: address, length and local key.
    fn sge(&self) -> abi::ibv_sge;

    /// The protection domain the key is valid in: the part's parent.
    fn pd(&self) -> *mut abi::ibv_pd;
}

// SAFETY: the registration is the region's own, and its range does not move with it; that
// the memory stays mapped while the region lives is `Mr::register`'s contract.
unsafe impl<W: World, A: Granted> CardBuffer for Mr<W, A> {
    fn pd(&self) -> *mut abi::ibv_pd {
        Mr::pd(self).as_non_null().as_ptr()
    }

    fn sge(&self) -> abi::ibv_sge {
        abi::ibv_sge {
            addr: self.iova(),
            // A request names at most 4 GiB less a byte: a longer region's start.
            length: u32::try_from(self.len().get()).unwrap_or(u32::MAX),
            lkey: self.lkey(),
        }
    }
}

// SAFETY: a registration is its own booking: its range is registered for as long as it lives,
// and its memory is the caller's, kept mapped by `Mr::register`'s contract. It keeps no mark: a
// registration lent through `Completions` is the device's until `next` hands it back.
unsafe impl<W: World, A: Granted> Booked for Mr<W, A> {
    fn mark_posted(&mut self) {}
    fn unpost(&mut self) {}
}

/// A part with a word of the program's beside it, lent and handed back together: the word
/// says what the part was for when its completion comes.
#[derive(Debug)]
pub struct Tagged<P, K> {
    /// The part a request names.
    pub part: P,
    /// The program's own word.
    pub tag: K,
}

// SAFETY: the part is what is named; the tag is the program's own word.
unsafe impl<P: CardBuffer, K> CardBuffer for Tagged<P, K> {
    fn sge(&self) -> abi::ibv_sge {
        self.part.sge()
    }

    fn pd(&self) -> *mut abi::ibv_pd {
        self.part.pd()
    }
}

// SAFETY: as the part's: the tag is the program's own word.
unsafe impl<P: Booked, K> Booked for Tagged<P, K> {
    fn mark_posted(&mut self) {
        self.part.mark_posted();
    }
    fn unpost(&mut self) {
        self.part.unpost();
    }
}

/// How many records one poll asks the queue for.
const BURST: usize = 16;

/// `EINVAL`, as the library answers it.
pub(crate) const EINVAL: i32 = 22;

/// Set on a slot's pair number for a request no destroy of a pair ends (a window's bind, a
/// receive on a shared queue): queue pair numbers are 24 bits, so no sweep's number matches
/// it.
pub(crate) const UNSWEPT: u32 = 1 << 31;

/// A completion queue, and everything lent to the device through it.
///
/// `T` is what a request lends (an [`Mr`], a [`Tagged`] one with the program's own word
/// beside it, or a part of the program's own [`CardBuffer`]), and `N` is how many may be out at
/// once. It owns a count of its [`Cq`]; queue pairs are made
/// on [`cq`](Self::cq), and each holds a count of the queue.
///
/// A completion is a value: [`poll`](Self::poll) reads the queue, and [`next`](Self::next)
/// hands back what was lent with its record. No code of the program's runs inside the
/// library, so every method takes `&self`.
///
/// What a drop does:
///
/// - **A queue pair destroyed with requests out answers nothing for them.** Destroy it with
///   [`destroy`](Self::destroy), which then hands each of its requests back as flushed; or
///   move the pair to the error state first and poll. A pair that is simply dropped leaves
///   its leases out until [`sweep`](Self::sweep) is told its number, or this value is
///   dropped: a queue that serves many short-lived pairs would otherwise fill for good.
/// - **The drop gives up its count of the queue,** and counts every lease left `abandoned` in
///   the [`Ledger`]. What completed and was not taken is dropped. What is still with the
///   device is dropped only where no other count of the queue is held (no pair made on it
///   lives, so the device names none of that memory); otherwise it is leaked, never freed while
///   a live pair may still reach it.
pub struct Completions<W: World, T, const N: usize> {
    /// `None` only once [`into_cq`](Self::into_cq) has taken it.
    cq: Option<Cq<W>>,
    pub(crate) door: RefCell<Door<T, N, Completion>>,
    /// The queue pair each slot's request was posted on; [`UNSWEPT`] set for a bind.
    pub(crate) pairs: [Cell<u32>; N],
}

impl<W: World, T, const N: usize> Completions<W, T, N> {
    /// Takes `cq` and `store`, the custody table the value owns from here. It makes no call
    /// of the library's.
    ///
    /// # Safety
    ///
    /// No queue pair names `cq` yet, and from here every request that completes on it is
    /// posted through this value, which alone polls it. The value is not forgotten
    /// (`mem::forget`) while a queue pair made on it lives.
    pub unsafe fn new(cq: Cq<W>, store: Leases<T, N, Completion>) -> Self {
        Self {
            cq: Some(cq),
            door: RefCell::new(Door::new(store)),
            pairs: [const { Cell::new(0) }; N],
        }
    }

    /// The queue, for a [`QpSpec`](crate::QpSpec) and for `req_notify_cq`. Never poll it
    /// through this.
    ///
    /// # Panics
    ///
    /// Never: the queue is there until the value is consumed.
    #[must_use]
    pub fn cq(&self) -> &Cq<W> {
        self.cq.as_ref().expect("the queue is taken only by value")
    }

    /// How many requests are with the device.
    #[must_use]
    pub fn outstanding(&self) -> u32 {
        self.door.borrow().outstanding()
    }

    /// What became of every lease so far.
    #[must_use]
    pub fn ledger(&self) -> Ledger {
        self.door.borrow().ledger()
    }

    /// Posts one receive into `lent`, which is the device's until [`next`](Self::next) hands
    /// it back.
    ///
    /// # Errors
    ///
    /// [`SubmitError`], with `lent` handed back: `Full` where `N` are out; `Refused` with
    /// the library's `errno` value (`ENOMEM`: the pair's receive queue is full), or with
    /// `EINVAL` and no call made where the pair's receive completions go to another queue or
    /// the part is registered in another domain than the pair's.
    ///
    /// # Safety
    ///
    /// `ops` was read for the device the queue is on.
    #[track_caller]
    pub unsafe fn recv<L>(
        &self,
        ops: &Bound<W, L>,
        qp: &Qp<W>,
        lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<post_recv>,
        T: CardBuffer,
    {
        // SAFETY: the pair is live, and its queues do not change.
        let completes_on = unsafe { (*qp.as_ptr()).recv_cq };
        if completes_on != self.cq().as_ptr() || lent.pd() != qp.pd().as_non_null().as_ptr() {
            return Err(SubmitError::Refused { code: EINVAL, lent });
        }
        let mut sge = lent.sge();
        let door = self.door.borrow();
        let lease = door.lend_booked(lent)?;
        self.pairs[lease.slot()].set(qp.qp_num());
        let mut wr = abi::ibv_recv_wr {
            wr_id: door.key(&lease),
            next: ptr::null_mut(),
            sg_list: &raw mut sge,
            num_sge: 1,
        };
        let mut bad = ptr::null_mut();
        // SAFETY: the pair is live and of the table's device; the request is one link, valid
        // for the read; its memory is registered and held by the lease until it completes.
        let code = unsafe { ops.post_recv(qp.as_ptr(), &raw mut wr, &raw mut bad) };
        door.settle_booked(lease, code)
    }

    /// Posts one receive into `lent` on the shared receive queue `srq`: the device's until
    /// [`next`](Self::next) hands it back, through the record of whichever pair consumed it.
    ///
    /// No pair's destroy is a word for it, nor a [`sweep`](Self::sweep): the receive stays on
    /// the shared queue for the next pair attached to it. It ends at its own record, or when
    /// this value is closed or dropped (after the shared queue is destroyed).
    ///
    /// # Errors
    ///
    /// As [`recv`](Self::recv): `EINVAL` with no call made where the part is registered in
    /// another domain than the shared queue's.
    ///
    /// # Safety
    ///
    /// `ops` was read for the device the queue is on, and every pair attached to `srq`, now
    /// or later, sends its receive completions to this value's queue.
    #[track_caller]
    pub unsafe fn recv_shared<L>(
        &self,
        ops: &Bound<W, L>,
        srq: &Srq<W>,
        lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<post_srq_recv>,
        T: CardBuffer,
    {
        if lent.pd() != srq.pd().as_non_null().as_ptr() {
            return Err(SubmitError::Refused { code: EINVAL, lent });
        }
        let mut sge = lent.sge();
        let door = self.door.borrow();
        let lease = door.lend_booked(lent)?;
        self.pairs[lease.slot()].set(UNSWEPT);
        let mut wr = abi::ibv_recv_wr {
            wr_id: door.key(&lease),
            next: ptr::null_mut(),
            sg_list: &raw mut sge,
            num_sge: 1,
        };
        let mut bad = ptr::null_mut();
        // SAFETY: the shared queue is live and of the table's device; the request is one
        // link, valid for the read; its memory is registered and held by the lease until it
        // completes.
        let code = unsafe { ops.post_srq_recv(srq.as_ptr(), &raw mut wr, &raw mut bad) };
        door.settle_booked(lease, code)
    }

    /// Posts one receive with no memory (`num_sge` 0): a credit that a peer's
    /// `RDMA_WRITE_WITH_IMM` or zero-length send consumes. `token` is held until the completion
    /// hands it back, beside the record whose `imm_data` and `opcode`
    /// (`RECV_RDMA_WITH_IMM`) say which write it was.
    ///
    /// A pair consumes its receives in the order they were posted, not in the order a program
    /// meant them for: match a completion to its turn by its `imm_data`, never by its token.
    ///
    /// # Errors
    ///
    /// As [`recv`](Self::recv).
    ///
    /// # Safety
    ///
    /// `ops` was read for the device the queue is on.
    #[track_caller]
    pub unsafe fn recv_credit<L>(
        &self,
        ops: &Bound<W, L>,
        qp: &Qp<W>,
        token: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<post_recv>,
    {
        // SAFETY: the pair is live, and its queues do not change.
        let completes_on = unsafe { (*qp.as_ptr()).recv_cq };
        if completes_on != self.cq().as_ptr() {
            return Err(SubmitError::Refused {
                code: EINVAL,
                lent: token,
            });
        }
        let door = self.door.borrow();
        let lease = door.lend(token)?;
        self.pairs[lease.slot()].set(qp.qp_num());
        let mut wr = abi::ibv_recv_wr {
            wr_id: door.key(&lease),
            next: ptr::null_mut(),
            sg_list: ptr::null_mut(),
            num_sge: 0,
        };
        let mut bad = ptr::null_mut();
        // SAFETY: the pair is live and of the table's device; the request is one link, valid
        // for the read, and names no memory.
        let code = unsafe { ops.post_recv(qp.as_ptr(), &raw mut wr, &raw mut bad) };
        door.settle(lease, code)
    }

    /// Whether `qp`'s sends complete on this value's queue.
    pub(crate) fn completes_sends_of(&self, qp: &Qp<W>) -> bool {
        // SAFETY: the pair is live, and its queues do not change.
        let completes_on = unsafe { (*qp.as_ptr()).send_cq };
        completes_on == self.cq().as_ptr()
    }

    /// Posts one send of `lent`'s bytes, which are the device's until [`next`](Self::next)
    /// hands them back. The request asks for its completion (`IBV_SEND_SIGNALED`): a lease
    /// ends by one.
    ///
    /// # Errors
    ///
    /// As [`recv`](Self::recv), for the pair's send queue.
    ///
    /// # Safety
    ///
    /// `ops` was read for the device the queue is on.
    #[track_caller]
    pub unsafe fn send<L>(
        &self,
        ops: &Bound<W, L>,
        qp: &Qp<W>,
        lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<post_send>,
        T: CardBuffer,
    {
        if !self.completes_sends_of(qp) || lent.pd() != qp.pd().as_non_null().as_ptr() {
            return Err(SubmitError::Refused { code: EINVAL, lent });
        }
        let mut sge = lent.sge();
        let door = self.door.borrow();
        let lease = door.lend_booked(lent)?;
        self.pairs[lease.slot()].set(qp.qp_num());
        let mut wr = abi::ibv_send_wr {
            wr_id: door.key(&lease),
            sg_list: &raw mut sge,
            num_sge: 1,
            opcode: abi::ibv_wr_opcode::SEND,
            send_flags: abi::ibv_send_flags::SIGNALED.0,
            ..Default::default()
        };
        let mut bad = ptr::null_mut();
        // SAFETY: the pair is live and of the table's device; the request is one link, valid
        // for the read, naming `lent`'s own registered memory, which the lease holds.
        let code = unsafe { ops.post_send(qp.as_ptr(), &raw mut wr, &raw mut bad) };
        door.settle_booked(lease, code)
    }

    /// Posts the send request `wr` (an RDMA read or write, a send with a word), with `lent`
    /// held until its completion. `wr_id` is set to the lease's key, `next` to null, and
    /// `IBV_SEND_SIGNALED` is added.
    ///
    /// # Errors
    ///
    /// As [`recv`](Self::recv), for the pair's send queue.
    ///
    /// # Safety
    ///
    /// `ops` was read for the device the queue is on. Every piece of memory `wr` names is
    /// owned by `lent`, registered while `lent` lives, and stays where it is when `lent` is
    /// moved; `wr.sg_list` is valid for a read of `wr.num_sge` pieces during the call.
    #[track_caller]
    pub unsafe fn post_send<L>(
        &self,
        ops: &Bound<W, L>,
        qp: &Qp<W>,
        wr: &mut abi::ibv_send_wr,
        lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<post_send>,
    {
        if !self.completes_sends_of(qp) {
            return Err(SubmitError::Refused { code: EINVAL, lent });
        }
        let door = self.door.borrow();
        let lease = door.lend(lent)?;
        // A bind is never swept: a pair's destroy is no word for a type 2 window bound
        // through it (the window stays bound, and a pair given the same number reaches it).
        let swept = if wr.opcode == abi::ibv_wr_opcode::BIND_MW {
            qp.qp_num() | UNSWEPT
        } else {
            qp.qp_num()
        };
        self.pairs[lease.slot()].set(swept);
        wr.wr_id = door.key(&lease);
        wr.next = ptr::null_mut();
        wr.send_flags |= abi::ibv_send_flags::SIGNALED.0;
        let mut bad = ptr::null_mut();
        // SAFETY: the pair is live and of the table's device; the request is one link, valid
        // for the read; its memory is the lease's, by this function's contract.
        let code = unsafe { ops.post_send(qp.as_ptr(), &raw mut *wr, &raw mut bad) };
        door.settle(lease, code)
    }

    /// One `poll_cq`: up to 16 records are read, and each ends its lease, which waits for
    /// [`next`](Self::next). It answers how many were read; fewer than 16 says the queue is
    /// empty.
    ///
    /// A record whose `wr_id` names no lease that is out (a request posted past this value,
    /// or answered twice) is counted `stray` in the [`Ledger`] and ends nothing.
    ///
    /// # Errors
    ///
    /// The library's failure: a negated `errno` value, or -1 with no reason.
    ///
    /// # Safety
    ///
    /// `ops` was read for the device the queue is on.
    pub unsafe fn poll<L>(&self, ops: &Bound<W, L>) -> Result<u32, c_int>
    where
        L: Binds<poll_cq>,
    {
        let mut burst = [MaybeUninit::<abi::ibv_wc>::uninit(); BURST];
        // SAFETY: the queue is live and of the table's device, and `burst` has room for 16.
        let got = unsafe { ops.poll_cq(self.cq().as_ptr(), 16, burst.as_mut_ptr().cast()) };
        let Ok(read) = usize::try_from(got) else {
            return Err(got);
        };
        let door = self.door.borrow();
        for record in &burst[..read.min(BURST)] {
            // SAFETY: the library wrote the first `read` records.
            let record = unsafe { record.assume_init() };
            door.arrive_key(record.wr_id, Completion::read(record));
        }
        Ok(got.cast_unsigned())
    }

    /// Destroys `qp`, then ends every lease of a request posted on it through this value, a
    /// window's bind apart:
    /// each comes back from [`next`](Self::next) with a record of this value's making, whose
    /// status is `WR_FLUSH_ERR`, whose `qp_num` is the pair's, and whose origin is
    /// [`Ended::DestroyAcked`]. It answers how many.
    ///
    /// A destroyed pair answers nothing, so without this its leases would stay out for as
    /// long as the queue lives. A bind (`BIND_MW`) is no request the destroy ends: the window
    /// stays bound, reachable by a later pair given the same number, so its lease stays out
    /// until the window is invalidated or freed and the bind's own record is read. Nor is a
    /// receive on a shared queue ([`recv_shared`](Self::recv_shared)) the pair's. A pair that completes on another queue is destroyed all the
    /// same, and nothing is flushed.
    ///
    /// # Errors
    ///
    /// The library's refusal, with the pair back and no lease ended.
    #[track_caller]
    pub fn destroy(&self, qp: Qp<W>) -> Result<u32, DestroyError<Qp<W>>> {
        // SAFETY: the pair is live for the borrow, and the library writes none of its fields
        // after the create.
        let raw = unsafe { &*qp.as_ptr() };
        let (send_cq, recv_cq) = (raw.send_cq, raw.recv_cq);
        let ours = send_cq == self.cq().as_ptr() || recv_cq == self.cq().as_ptr();
        let qp_num = qp.qp_num();
        qp.destroy()?;
        if !ours {
            return Ok(0);
        }
        // SAFETY: the pair of that number on this queue was destroyed just above.
        Ok(unsafe { self.sweep(qp_num) })
    }

    /// Ends every lease of a request posted on the pair numbered `qp_num`, as
    /// [`destroy`](Self::destroy) does: for a pair that was destroyed elsewhere (dropped).
    ///
    /// # Safety
    ///
    /// The pair of that number on this queue's device is destroyed: the device uses nothing
    /// its requests named.
    pub unsafe fn sweep(&self, qp_num: u32) -> u32 {
        self.door.borrow().flush(
            |slot| self.pairs[slot].get() == qp_num,
            |wr_id| Completion {
                wc: abi::ibv_wc {
                    wr_id,
                    status: abi::ibv_wc_status::WR_FLUSH_ERR,
                    qp_num,
                    ..Default::default()
                },
                ended: Ended::DestroyAcked,
            },
        )
    }

    /// The oldest completion not yet taken: what was lent, and the record of how its request
    /// ended, with whose word it is ([`Completion`]). Only `wr_id`, `status`, `qp_num` and
    /// `vendor_err` mean anything unless the status is `SUCCESS`.
    pub fn next(&self) -> Option<(T, Completion)> {
        self.door.borrow_mut().next()
    }

    /// Gives the queue back, without its leases: a completion not yet taken is dropped.
    ///
    /// # Errors
    ///
    /// The value itself, while a request is with the device.
    pub fn into_cq(mut self) -> Result<Cq<W>, Self> {
        if self.outstanding() > 0 {
            return Err(self);
        }
        match self.cq.take() {
            Some(cq) => Ok(cq),
            None => Err(self),
        }
    }

    /// Ends the value now, if nothing it lent can still be reached, and answers the final
    /// [`Ledger`]: what completed and was not taken, and what is still with the device, is
    /// dropped (counted abandoned).
    ///
    /// # Errors
    ///
    /// The value itself, while a request is with the device and a pair made on the queue
    /// lives (a pair, or a clone of the queue, holds a count of it): the device may still
    /// reach what is out, so ending now would leak it. Destroy the pairs, or move them to
    /// the error state and take what flushes, then close again.
    pub fn close(self) -> Result<Ledger, Self> {
        let shared = self.cq.as_ref().is_some_and(|cq| cq.counts() > 1);
        if shared && self.outstanding() > 0 {
            return Err(self);
        }
        Ok(self.finish())
    }

    /// Ends the value as its drop does, and answers the final [`Ledger`]: what completed and
    /// was not taken is dropped; what is still with the device is dropped where no pair of
    /// the queue lives, and otherwise leaked: never dropped, so a lent registration is never
    /// deregistered and its memory must never be freed. Both are counted abandoned;
    /// [`close`](Self::close) refuses rather than leak.
    pub fn finish(mut self) -> Ledger {
        self.end();
        self.door.borrow().ledger()
    }

    fn end(&mut self) {
        let cq = self.cq.take();
        // A pair made on the queue holds a count of it: while one lives, the device may still
        // reach what is out, which is then leaked.
        let shared = cq.as_ref().is_some_and(|cq| cq.counts() > 1);
        self.door.get_mut().end(
            move || drop(cq),
            |lent, status| {
                if status.is_none() && shared {
                    mem::forget(lent);
                } else {
                    drop(lent);
                }
            },
        );
    }
}

impl<W: World, T, const N: usize> Drop for Completions<W, T, N> {
    fn drop(&mut self) {
        self.end();
    }
}

impl<W: World, T, const N: usize> fmt::Debug for Completions<W, T, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Completions")
            .field("cq", &self.cq)
            .field("outstanding", &self.outstanding())
            .finish_non_exhaustive()
    }
}

impl<W: World, T, const N: usize> Completes for Completions<W, T, N> {
    type Lent = T;
    type Status = Completion;
    type Delivery = Polled;
    fn outstanding(&self) -> u32 {
        Completions::outstanding(self)
    }
}

impl<W: World, L, T, const N: usize> Yields<Bound<W, L>> for Completions<W, T, N>
where
    L: Binds<poll_cq>,
{
    /// As [`Completions::poll`]: how many records were read, or the library's negative
    /// answer.
    unsafe fn poll(&mut self, lib: &Bound<W, L>) -> i32 {
        // SAFETY: the caller's contract is the inherent method's.
        match unsafe { Completions::poll(self, lib) } {
            Ok(read) => read.cast_signed(),
            Err(code) => code,
        }
    }
    fn next(&mut self) -> Option<(T, Completion)> {
        Completions::next(self)
    }
}
