//! The same lease over a polled library (the shape of libibverbs): the context is a 64-bit
//! number, no callback exists, and completions come out of a queue the caller polls. Native
//! shape `Polled`; `into_inline` is the adapter the other way.

use core::marker::PhantomData;
use core::mem::ManuallyDrop;
use core::ptr::NonNull;

use super::mock::{self, MockWq, Wc};
use crate::lease::{Delivery, Door, Inline, Leases, Ledger, Polled, Status, SubmitError};

const BURST: usize = 16;

/// A work queue, owned.
pub struct Wq<T, D: Delivery, const N: usize> {
    raw: NonNull<MockWq>,
    door: Door<T, N>,
    shape: PhantomData<D>,
}

impl<T, D: Delivery, const N: usize> Wq<T, D, N> {
    /// Posts work, lending `lent` until its completion is polled.
    ///
    /// # Errors
    ///
    /// [`SubmitError`], with `lent` handed back.
    pub fn post(&mut self, lent: T) -> Result<(), SubmitError<T>> {
        let lease = self.door.lend(lent)?;
        // SAFETY: the queue is live.
        let code = unsafe { mock::wq_post(self.raw.as_ptr(), self.door.key(&lease)) };
        self.door.settle(lease, code)
    }

    /// Polls the library once and marks what came back. Answers how many.
    #[inline]
    fn reap(&mut self) -> usize {
        let mut wcs = [Wc::default(); BURST];
        // SAFETY: the queue is live and `wcs` holds `BURST` entries.
        let n = unsafe { mock::wq_poll(self.raw.as_ptr(), 16, wcs.as_mut_ptr()) };
        let n = usize::try_from(n).unwrap_or(0);
        for wc in &wcs[..n] {
            self.door.arrive_key(wc.wr_id, Status(wc.status));
        }
        n
    }

    /// How many leases are with the device.
    #[must_use]
    pub fn outstanding(&self) -> u32 {
        self.door.outstanding()
    }
    /// What became of every lease so far.
    #[must_use]
    pub fn ledger(&self) -> Ledger {
        self.door.ledger()
    }
    /// Test hook: the library answers `wr_id` once more.
    pub fn again(&mut self, wr_id: u64) {
        // SAFETY: the queue is live.
        unsafe { mock::wq_again(self.raw.as_ptr(), wr_id) }
    }
}

impl<T, const N: usize> Wq<T, Polled, N> {
    /// Makes a queue in its library's native shape: polled.
    ///
    /// # Panics
    ///
    /// Never: the mock answers a queue.
    pub fn new(store: Leases<T, N>) -> Self {
        let door = Door::new(store);
        // SAFETY: the mock's own contract: none.
        let raw = unsafe { mock::wq_create() };
        Self {
            raw: NonNull::new(raw).expect("the mock never answers null"),
            door,
            shape: PhantomData,
        }
    }

    /// Polls the device; answers how many completions came back.
    pub fn poll(&mut self) -> usize {
        self.reap()
    }

    /// The oldest completion not yet taken.
    #[inline]
    #[expect(
        clippy::should_implement_trait,
        reason = "polled between takes: no iterator"
    )]
    pub fn next(&mut self) -> Option<(T, Status)> {
        self.door.next()
    }

    /// The adapter, asked for by name: completions run `H` inside `poll`.
    #[must_use]
    pub fn into_inline<H: FnMut(T, Status)>(self) -> Wq<T, Inline<H>, N> {
        let this = ManuallyDrop::new(self);
        // SAFETY: `this` is never used or dropped again, so the door is moved out once.
        let door = unsafe { core::ptr::read(&raw const this.door) };
        Wq {
            raw: this.raw,
            door,
            shape: PhantomData,
        }
    }
}

impl<T, H: FnMut(T, Status), const N: usize> Wq<T, Inline<H>, N> {
    /// Polls the device and runs `handler` for each completion, inside this call.
    pub fn poll(&mut self, handler: &mut H) -> usize {
        let n = self.reap();
        while let Some((lent, status)) = self.door.next() {
            handler(lent, status);
        }
        n
    }
}

impl<T, D: Delivery, const N: usize> Wq<T, D, N> {
    /// Ends the owner as its drop does, and answers the final ledger.
    pub fn finish(self) -> Ledger {
        let this = ManuallyDrop::new(self);
        let raw = this.raw.as_ptr();
        this.door.end(
            // SAFETY: the queue is live and never used again. It answers no key afterwards.
            || unsafe { mock::wq_destroy(raw) },
            |lent, _| drop(lent),
        );
        let ledger = this.door.ledger();
        // SAFETY: `this` is never used or dropped again, so the door is moved out once.
        drop(unsafe { core::ptr::read(&raw const this.door) });
        ledger
    }
}

impl<T, D: Delivery, const N: usize> Drop for Wq<T, D, N> {
    fn drop(&mut self) {
        let raw = self.raw.as_ptr();
        // The library never gives back what is out: the door ends each lease, once.
        self.door.end(
            // SAFETY: the queue is live and never used again. It answers no key afterwards.
            || unsafe { mock::wq_destroy(raw) },
            |lent, _| drop(lent),
        );
    }
}
