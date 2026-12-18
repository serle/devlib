//! An owner of a callback library, over the mock: a queue pair. Its delivery shape is in its
//! type: `Pair<.., Inline<H>, ..>` runs the handler inside the library's callback;
//! `Pair<.., Polled, ..>` is the adapter, made only by `into_polled`.

use core::ffi::{c_int, c_void};
use core::marker::PhantomData;
use core::mem::ManuallyDrop;
use core::ptr::NonNull;

use super::mock::{self, CmdCb, MockPair};
use crate::lease::{
    self, Completes, Delivers, Delivery, Dispatches, Door, Inline, Inside, Leases, Ledger, Polled,
    Status, SubmitError, Turns, Yields,
};

/// The pair's parent, which it borrows.
#[derive(Debug)]
pub struct Controller(());

impl Controller {
    /// Attaches.
    #[must_use]
    pub fn attach() -> Self {
        Self(())
    }
    /// Detaches.
    pub fn detach(self) {}
}

/// What a handler is given: the calls legal inside a callback, and nothing else.
pub struct Within<'a, T, const N: usize> {
    inside: Inside<'a, T, N>,
    cb: CmdCb,
}

impl<T, const N: usize> Within<'_, T, N> {
    /// Submits a read from inside a callback. Completions this submit causes are delivered
    /// after the running handler returns, never inside it.
    ///
    /// # Errors
    ///
    /// As [`Pair::read`]'s.
    pub fn read(&mut self, lent: T) -> Result<(), SubmitError<T>> {
        let lease = self.inside.lend(lent)?;
        // SAFETY: the pair is live (a dispatch point of its owner is running) and `cb` is the
        // owner's own trampoline for this table.
        let code = unsafe {
            mock::mock_submit(
                self.inside.handle().cast(),
                self.cb,
                self.inside.context(&lease),
            )
        };
        self.inside.settle(lease, code)
    }

    /// How many leases are with the device.
    #[must_use]
    pub fn outstanding(&self) -> u32 {
        self.inside.outstanding()
    }
}

/// Names the handler of an inline pair.
struct Completed<H>(PhantomData<fn(H)>);

impl<T, H, const N: usize> Delivers<T, Status, N> for Completed<H>
where
    H: FnMut(T, Status, &mut Within<'_, T, N>),
{
    type Handler = H;
    fn deliver(handler: &mut H, lent: T, status: Status, inside: &Inside<'_, T, N>) {
        let mut within = Within {
            inside: *inside,
            cb: arrived::<T, H, N>,
        };
        handler(lent, status, &mut within);
    }
}

/// The callback the library is given for an inline pair.
unsafe extern "C" fn arrived<T, H, const N: usize>(arg: *mut c_void, status: c_int)
where
    H: FnMut(T, Status, &mut Within<'_, T, N>),
{
    // SAFETY: `arg` is the context a submit of this table gave the library, and every
    // dispatch point of the pair is entered with an `H`.
    unsafe { lease::arrived::<Completed<H>, T, Status, N>(arg, Status(status)) };
}

/// The callback for a polled pair: it queues, and runs no consumer code.
unsafe extern "C" fn queued<T, const N: usize>(arg: *mut c_void, status: c_int) {
    // SAFETY: as `arrived`'s.
    unsafe { lease::queued::<T, Status, N>(arg, Status(status)) };
}

/// A queue pair, owned. `D` is its delivery shape.
pub struct Pair<'c, T, D: Delivery, const N: usize> {
    raw: NonNull<MockPair>,
    door: Door<T, N>,
    parent: PhantomData<&'c Controller>,
    shape: PhantomData<D>,
}

impl<'c, T, H, const N: usize> Pair<'c, T, Inline<H>, N>
where
    H: FnMut(T, Status, &mut Within<'_, T, N>),
{
    /// Makes a pair in its library's native shape: inline callbacks.
    ///
    /// # Panics
    ///
    /// Never: the mock answers a pair.
    pub fn new(_ctrlr: &'c Controller, store: Leases<T, N>, depth: u32) -> Self {
        let door = Door::new(store);
        // SAFETY: the mock's own contract: none.
        let raw = unsafe { mock::mock_alloc(depth) };
        door.set_handle(raw.cast());
        Self {
            raw: NonNull::new(raw).expect("the mock never answers null"),
            door,
            parent: PhantomData,
            shape: PhantomData,
        }
    }

    /// Submits a read, lending `lent` until its completion. A dispatch point: after a reset
    /// the library runs the callbacks of the commands that were out inside this call, so it
    /// takes the handler.
    ///
    /// # Errors
    ///
    /// [`SubmitError`], with `lent` handed back.
    pub fn read(&mut self, lent: T, handler: &mut H) -> Result<(), SubmitError<T>> {
        let raw = self.raw.as_ptr();
        self.door.dispatch::<Completed<H>, _>(handler, |door| {
            let lease = door.lend(lent)?;
            // SAFETY: the pair is live, and the callback is this table's.
            let code = unsafe { mock::mock_submit(raw, arrived::<T, H, N>, door.context(&lease)) };
            door.settle(lease, code)
        })
    }

    /// Polls: the handler runs once for each command that has ended, inside this call.
    pub fn poll(&mut self, most: u32, handler: &mut H) -> i32 {
        let raw = self.raw.as_ptr();
        // SAFETY: the pair is live; the handler is set for the callbacks this runs.
        self.door
            .dispatch::<Completed<H>, _>(handler, |_| unsafe { mock::mock_poll(raw, most) })
    }

    /// A row the catalogue WRONGLY declares quiet ("its callback runs in a later poll"): the
    /// same submit, with no dispatch point entered. A callback that arrives inside it is
    /// counted `undeclared`, and in a checked build the pair's next dispatch point fails.
    ///
    /// # Errors
    ///
    /// As [`read`](Self::read)'s.
    #[track_caller]
    pub fn read_declared_quiet(&mut self, lent: T) -> Result<(), SubmitError<T>> {
        if self.door.is_poisoned() {
            return Err(SubmitError::Poisoned(lent));
        }
        let (raw, door) = (self.raw.as_ptr(), &self.door);
        // The lease is started and judged by hand, with no dispatch point around the call.
        let lease = door.lend_quietly(lent)?;
        // SAFETY: as `read`'s.
        let code = unsafe { mock::mock_submit(raw, arrived::<T, H, N>, door.context(&lease)) };
        door.settle_quietly(lease, code)
    }

    /// Ends the pair with its handler: the commands still out are told aborted, through it.
    pub fn close(self, handler: &mut H) -> Ledger {
        let mut this = ManuallyDrop::new(self);
        let raw = this.raw.as_ptr();
        let ledger = this.door.close::<Completed<H>>(
            handler,
            // SAFETY: the pair is live and is not used again: its drop does not run.
            |_| unsafe { mock::mock_free(raw) },
            |lent, _| drop(lent),
        );
        // SAFETY: `this` is never used or dropped again, so the door, with the custody table
        // it owns, is moved out and dropped once.
        drop(unsafe { core::ptr::read(&raw const this.door) });
        ledger
    }

    /// The adapter, asked for by name: the same pair, its completions queued for the consumer
    /// to take. It needs no storage of its own: the queue is threaded through the lease
    /// slots.
    #[must_use]
    pub fn into_polled(self) -> Pair<'c, T, Polled, N> {
        let this = ManuallyDrop::new(self);
        // SAFETY: `this` is never used or dropped again, so the door is moved out once.
        let door = unsafe { core::ptr::read(&raw const this.door) };
        Pair {
            raw: this.raw,
            door,
            parent: PhantomData,
            shape: PhantomData,
        }
    }
}

impl<T, const N: usize> Pair<'_, T, Polled, N> {
    /// Submits a read. A slot stays taken until its completion is taken with `next`, so a
    /// consumer that does not drain is answered `Full` here.
    ///
    /// # Errors
    ///
    /// [`SubmitError`], with `lent` handed back.
    pub fn read(&mut self, lent: T) -> Result<(), SubmitError<T>> {
        let lease = self.door.lend(lent)?;
        // SAFETY: the pair is live, and the callback is this table's.
        let code = unsafe {
            mock::mock_submit(self.raw.as_ptr(), queued::<T, N>, self.door.context(&lease))
        };
        self.door.settle(lease, code)
    }

    /// Polls the device: completions are queued, and no consumer code runs.
    pub fn poll(&mut self, most: u32) -> i32 {
        let raw = self.raw.as_ptr();
        // SAFETY: the pair is live.
        self.door.turn(|_| unsafe { mock::mock_poll(raw, most) })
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
}

impl<T, D: Delivery, const N: usize> Pair<'_, T, D, N> {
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

    /// The raw pair.
    #[must_use]
    pub fn as_ptr(&self) -> *mut MockPair {
        self.raw.as_ptr()
    }

    /// Test hook: a reset.
    pub fn reset(&mut self) {
        // SAFETY: the pair is live. This row runs no callback.
        unsafe { mock::mock_reset(self.raw.as_ptr()) }
    }
    /// Test hook: the next command is never answered.
    pub fn lose_next(&mut self) {
        // SAFETY: as `reset`'s.
        unsafe { mock::mock_lose_next(self.raw.as_ptr()) }
    }
    /// Test hook: the next command is answered twice.
    pub fn twice_next(&mut self) {
        // SAFETY: as `reset`'s.
        unsafe { mock::mock_twice_next(self.raw.as_ptr()) }
    }
    /// Test hook: the next command completes inside its submit.
    pub fn inline_next(&mut self) {
        // SAFETY: as `reset`'s.
        unsafe { mock::mock_inline_next(self.raw.as_ptr()) }
    }
}

impl<T, D: Delivery, const N: usize> Pair<'_, T, D, N> {
    /// Ends the owner as its drop does, and answers the final ledger.
    pub fn finish(self) -> Ledger {
        let this = ManuallyDrop::new(self);
        let raw = this.raw.as_ptr();
        this.door.end(
            // SAFETY: the pair is live and never used again. No handler is set, so the
            // callbacks this runs only queue.
            || unsafe { mock::mock_free(raw) },
            |lent, _| drop(lent),
        );
        let ledger = this.door.ledger();
        // SAFETY: `this` is never used or dropped again, so the door is moved out once.
        drop(unsafe { core::ptr::read(&raw const this.door) });
        ledger
    }
}

impl<T, D: Delivery, const N: usize> Drop for Pair<'_, T, D, N> {
    fn drop(&mut self) {
        let raw = self.raw.as_ptr();
        // Inside one of this owner's own dispatch points the door refuses: safe code cannot
        // get here, a raw copy can, and freeing now is the hang and the use after free.
        self.door.end(
            // SAFETY: the pair is live and never used again. No handler is set, so the
            // callbacks this runs only queue.
            || unsafe { mock::mock_free(raw) },
            |lent, _| drop(lent),
        );
    }
}

impl<T, D: Delivery, const N: usize> Completes for Pair<'_, T, D, N> {
    type Lent = T;
    type Status = Status;
    type Delivery = D;
    fn outstanding(&self) -> u32 {
        Pair::outstanding(self)
    }
}

impl<T, H, const N: usize> Dispatches<(), H> for Pair<'_, T, Inline<H>, N>
where
    H: FnMut(T, Status, &mut Within<'_, T, N>),
{
    unsafe fn dispatch(&mut self, (): &(), handler: &mut H) -> i32 {
        self.poll(0, handler)
    }
}

impl<T, const N: usize> Yields<()> for Pair<'_, T, Polled, N> {
    unsafe fn poll(&mut self, (): &()) -> i32 {
        Pair::<T, Polled, N>::poll(self, 0)
    }
    fn next(&mut self) -> Option<(T, Status)> {
        Pair::<T, Polled, N>::next(self)
    }
}

impl<T, H, const N: usize> Turns<(), H> for Pair<'_, T, Inline<H>, N>
where
    H: FnMut(T, Status, &mut Within<'_, T, N>),
{
    unsafe fn turn(&mut self, (): &(), sink: &mut H) -> i32 {
        self.poll(0, sink)
    }
}

impl<T, K: FnMut(T, Status), const N: usize> Turns<(), K> for Pair<'_, T, Polled, N> {
    unsafe fn turn(&mut self, (): &(), sink: &mut K) -> i32 {
        let n = Pair::<T, Polled, N>::poll(self, 0);
        while let Some((lent, status)) = Pair::<T, Polled, N>::next(self) {
            sink(lent, status);
        }
        n
    }
}
