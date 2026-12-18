//! The block requests of one SPDK thread, owned: [`BlockQueue`]. It keeps what each request
//! lends in the custody table it owns ([`Leases`]), polls the thread, and frees each finished
//! request.

use core::cell::RefCell;
use core::ffi::c_void;
use core::fmt;
use core::marker::PhantomData;
use core::mem::ManuallyDrop;
use core::ptr::{self, NonNull};

use devlib::lease::{
    self, Anchor, Completes, Delivers, Delivery, Dispatches, Door, Inline, Inside, Leases, Ledger,
    Polled, SubmitError, Yields,
};
use devlib::{Binds, Creator, One};
use worldports::{Booked, World};

use crate::abi;
use crate::catalogue::{
    Bound, spdk_bdev_flush_blocks, spdk_bdev_free_io, spdk_bdev_read_blocks,
    spdk_bdev_write_blocks, spdk_thread_poll,
};
use crate::io_channel::IoChannel;
use crate::payload::{IoBuffer, Span};

/// What a trampoline needs of its owner: the row that frees a request; and a count of every
/// channel a request of the queue went out on, so none is put while a request of it is out or
/// unfreed. The owner keeps it in an [`Anchor`], so that the lease table's handle word stays
/// right when the owner moves; it is freed only once the queue has ended.
struct Hold<W: World> {
    free: Bound<W, One<spdk_bdev_free_io>>,
    channels: RefCell<Vec<IoChannel<W>>>,
}

impl<W: World> Hold<W> {
    /// Keeps a count of `ch`, the first time a request goes out on it: a compare per channel
    /// the queue has used, and a count only once per channel.
    fn keep(&self, ch: &IoChannel<W>) {
        let mut channels = self.channels.borrow_mut();
        if !channels.iter().any(|kept| kept.as_ptr() == ch.as_ptr()) {
            channels.push(ch.clone());
        }
    }
}

/// Frees a finished request through its owner's row.
///
/// # Safety
///
/// `arg` is a context of a `BlockQueue<W, T, _, N>`'s table, and `request` is the finished
/// request the library handed its callback.
unsafe fn free_request<W: World, T, const N: usize>(
    arg: *mut c_void,
    request: *mut abi::spdk_bdev_io,
) {
    // SAFETY: by this function's contract.
    let hold = unsafe { lease::handle_of::<T, bool, N>(arg) }.cast::<Hold<W>>();
    // SAFETY: the handle is the owner's allocation, freed only by an owner that ended, after
    // which no request of its is out.
    let hold = unsafe { &*hold };
    // SAFETY: the request is finished and its channel is live: the queue holds a count of
    // every channel a request of its was submitted on.
    unsafe { hold.free.always().spdk_bdev_free_io(request) };
}

/// What a handler of a [`BlockQueue`] is given beside its completion: the submits the library
/// allows inside a request's callback.
///
/// It offers `read` and `write`. The library also allows a flush there, and the free of a
/// request (the catalogue's `inside:` is its whole list); the queue frees each request
/// itself, and a handler that needs a flush makes it at the queue's next submit.
pub struct WithinThread<'a, W: World, T, const N: usize> {
    inside: Inside<'a, T, N, bool>,
    cb: abi::spdk_bdev_io_completion_cb,
    hold: &'a Hold<W>,
}

impl<W: World, T: IoBuffer, const N: usize> WithinThread<'_, W, T, N> {
    /// Submits a read from inside a handler.
    ///
    /// # Errors
    ///
    /// As [`BlockQueue::read`]'s.
    ///
    /// # Safety
    ///
    /// As [`BlockQueue::read`]'s.
    #[track_caller]
    pub unsafe fn read<L>(
        &mut self,
        lib: &Bound<W, L>,
        ch: &IoChannel<W>,
        at: Span,
        mut lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_bdev_read_blocks>,
    {
        let (d, c, to) = (ch.desc().as_ptr(), ch.as_ptr(), lent.as_mut_ptr());
        self.hold.keep(ch);
        let lease = self.inside.lend_booked(lent)?;
        let arg = self.inside.context(&lease);
        // SAFETY: the channel and its descriptor are live; `cb` is the owner's trampoline.
        let code =
            unsafe { lib.spdk_bdev_read_blocks(d, c, to, at.offset, at.count, self.cb, arg) };
        self.inside.settle_booked(lease, code)
    }

    /// Submits a write from inside a handler.
    ///
    /// # Errors
    ///
    /// As [`BlockQueue::read`]'s.
    ///
    /// # Safety
    ///
    /// As [`BlockQueue::read`]'s.
    #[track_caller]
    pub unsafe fn write<L>(
        &mut self,
        lib: &Bound<W, L>,
        ch: &IoChannel<W>,
        at: Span,
        mut lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_bdev_write_blocks>,
    {
        let (d, c, from) = (ch.desc().as_ptr(), ch.as_ptr(), lent.as_mut_ptr());
        self.hold.keep(ch);
        let lease = self.inside.lend_booked(lent)?;
        let arg = self.inside.context(&lease);
        // SAFETY: as `read`'s.
        let code =
            unsafe { lib.spdk_bdev_write_blocks(d, c, from, at.offset, at.count, self.cb, arg) };
        self.inside.settle_booked(lease, code)
    }
}

impl<W: World, T, const N: usize> fmt::Debug for WithinThread<'_, W, T, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WithinThread")
            .field("outstanding", &self.inside.outstanding())
            .finish_non_exhaustive()
    }
}

/// Names the handler of an inline queue.
struct Completed<W, H>(PhantomData<fn(W, H)>);

impl<W: World, T, H, const N: usize> Delivers<T, bool, N> for Completed<W, H>
where
    H: FnMut(T, bool, &mut WithinThread<'_, W, T, N>),
{
    type Handler = H;
    fn deliver(handler: &mut H, lent: T, ok: bool, inside: &Inside<'_, T, N, bool>) {
        // SAFETY: the handle is the queue's anchored `Hold`, set at its making and freed only
        // once the queue has ended, after which no handler runs.
        let hold = unsafe { &*inside.handle().cast::<Hold<W>>() };
        let mut within = WithinThread {
            inside: *inside,
            cb: arrived::<W, T, H, N>,
            hold,
        };
        handler(lent, ok, &mut within);
    }
}

/// The callback the library is given for an inline queue: the request is freed, and then the
/// handler is given what it lent.
unsafe extern "C" fn arrived<W: World, T, H, const N: usize>(
    request: *mut abi::spdk_bdev_io,
    ok: bool,
    arg: *mut c_void,
) where
    H: FnMut(T, bool, &mut WithinThread<'_, W, T, N>),
{
    // SAFETY: `arg` is the context a submit of this table gave the library.
    unsafe { free_request::<W, T, N>(arg, request) };
    // SAFETY: as above, and every dispatch point of the queue is entered with an `H`.
    unsafe { lease::arrived::<Completed<W, H>, T, bool, N>(arg, ok) };
}

/// The callback for a polled queue: the request is freed and its lease waits to be taken.
unsafe extern "C" fn queued<W: World, T, const N: usize>(
    request: *mut abi::spdk_bdev_io,
    ok: bool,
    arg: *mut c_void,
) {
    // SAFETY: `arg` is the context a submit of this table gave the library.
    unsafe { free_request::<W, T, N>(arg, request) };
    // SAFETY: as above.
    unsafe { lease::queued::<T, bool, N>(arg, ok) };
}

/// The block requests of one SPDK thread, owned.
///
/// A request's completion callback runs inside a poll of its thread, so the owner of the
/// requests is the thing that polls: one `BlockQueue` for one `spdk_thread`, whichever
/// channels its requests go out on. `T` is what a request lends, `N` how many may be out,
/// and `D` when the program's code runs for a completion, as a
/// [`QueuePair`](crate::QueuePair)'s: [`Inline<H>`] from [`new`](Self::new), [`Polled`] from
/// [`into_polled`](Self::into_polled). A completion is `true` for a request that succeeded.
///
/// **A finished request is freed by the queue,** before the handler is given what was lent:
/// `spdk_bdev_free_io` gives a request back through its channel, and the queue holds a count of
/// every channel it submits on (taken the first time a request goes out on it, and given back
/// when the queue has ended), so no channel is put while a request of it is out or unfreed.
///
/// | At the drop | What happens |
/// |---|---|
/// | in the process that made it, with requests out | the thread is polled until each has come back (the library has no call that takes a request back); no handler runs, each lent value is dropped and counted `abandoned`. [`close`](Self::close) is the same with the handler |
/// | with none out, or in a forked child | nothing |
///
/// It owns no end of the thread: the thread is made, exited and destroyed by its own rows.
/// Neither `Send` nor `Sync`, neither `Copy` nor `Clone`.
pub struct BlockQueue<W: World, T, D: Delivery, const N: usize> {
    thread: NonNull<abi::spdk_thread>,
    door: Door<T, N, bool>,
    hold: Anchor<Hold<W>>,
    poll: Bound<W, One<spdk_thread_poll>>,
    made_by: Creator,
    shape: PhantomData<D>,
}

impl<W: World, T, D: Delivery, const N: usize> BlockQueue<W, T, D, N> {
    fn make<L>(
        lib: &Bound<W, L>,
        thread: NonNull<abi::spdk_thread>,
        store: Leases<T, N, bool>,
    ) -> Self
    where
        L: Binds<spdk_bdev_free_io> + Binds<spdk_thread_poll>,
    {
        let hold = Anchor::new(Hold {
            free: lib.only::<spdk_bdev_free_io>(),
            channels: RefCell::new(Vec::new()),
        });
        let door = Door::new(store);
        door.set_handle(hold.as_ptr().cast());
        Self {
            thread,
            door,
            hold,
            poll: lib.only::<spdk_thread_poll>(),
            made_by: Creator::of(lib.world()),
            shape: PhantomData,
        }
    }

    /// How many requests are out.
    #[must_use]
    pub fn outstanding(&self) -> u32 {
        self.door.outstanding()
    }

    /// What became of every lease so far: a test asserts it at its end.
    #[must_use]
    pub fn ledger(&self) -> Ledger {
        self.door.ledger()
    }

    /// The thread the queue polls.
    #[must_use]
    pub const fn thread(&self) -> *mut abi::spdk_thread {
        self.thread.as_ptr()
    }

    fn reshaped<E: Delivery>(self) -> BlockQueue<W, T, E, N> {
        let this = ManuallyDrop::new(self);
        // SAFETY: `this` is never used or dropped again, so each field is moved out once.
        let door = unsafe { ptr::read(&raw const this.door) };
        // SAFETY: as the door's.
        let hold = unsafe { ptr::read(&raw const this.hold) };
        // SAFETY: as the door's.
        let poll = unsafe { ptr::read(&raw const this.poll) };
        BlockQueue {
            thread: this.thread,
            door,
            hold,
            poll,
            made_by: this.made_by,
            shape: PhantomData,
        }
    }
}

/// What a queue's end needs beside its door: the thread, the row that polls it, and who made
/// the queue.
struct Drain<'a, W: World> {
    thread: NonNull<abi::spdk_thread>,
    poll: &'a Bound<W, One<spdk_thread_poll>>,
    made_by: Creator,
}

impl<W: World> Drain<'_, W> {
    /// Polls the thread until no request of `door`'s is out: the wait a drop and a close
    /// make. In a forked child it polls nothing.
    fn run<T, const N: usize>(&self, door: &Door<T, N, bool>) {
        if !self.made_by.is_current(self.poll.world()) {
            return;
        }
        while door.outstanding() != 0 {
            // SAFETY: the thread is live and current on this OS thread, by `new`'s contract.
            let _ = unsafe {
                self.poll
                    .always()
                    .spdk_thread_poll(self.thread.as_ptr(), 0, 0)
            };
        }
    }
}

impl<W: World, T, H, const N: usize> BlockQueue<W, T, Inline<H>, N>
where
    H: FnMut(T, bool, &mut WithinThread<'_, W, T, N>),
{
    /// The queue of `thread`'s block requests, in the library's own shape: a completion is a
    /// call of the handler, inside a poll of the thread. It makes no call of the library's.
    ///
    /// # Safety
    ///
    /// `lib` is of the world the thread was made in. `thread` is live until the queue is
    /// dropped, and is the calling OS thread's current `spdk_thread` whenever the queue is
    /// used or dropped. It is the thread's one queue, and while a request is out the thread
    /// is polled through it alone.
    pub unsafe fn new<L>(
        lib: &Bound<W, L>,
        thread: NonNull<abi::spdk_thread>,
        store: Leases<T, N, bool>,
    ) -> Self
    where
        L: Binds<spdk_bdev_free_io> + Binds<spdk_thread_poll>,
    {
        Self::make(lib, thread, store)
    }

    /// Reads `at.count` blocks from `at.offset` of the channel's bdev into `lent`, which is
    /// the device's until the handler is given it back.
    ///
    /// It takes the handler because the library's source has two places where a request's
    /// callback is called inside the submit (both where a request is split into several);
    /// none was seen to run so for these rows.
    ///
    /// # Errors
    ///
    /// [`SubmitError`], with `lent` handed back: `Full`; `Refused` with the library's code
    /// (`-ENOMEM`: no request is free; `-EINVAL`: past the bdev's end; `-EBADF`: a write on
    /// a descriptor opened for reading); `Poisoned`.
    ///
    /// # Safety
    ///
    /// `lib` is of the queue's world and `ch` is a channel the queue's thread got. `lent` is
    /// at least the blocks' bytes, aligned as the bdev asks.
    #[track_caller]
    pub unsafe fn read<L>(
        &mut self,
        lib: &Bound<W, L>,
        ch: &IoChannel<W>,
        at: Span,
        mut lent: T,
        handler: &mut H,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_bdev_read_blocks>,
        T: IoBuffer,
    {
        let (d, c, to) = (ch.desc().as_ptr(), ch.as_ptr(), lent.as_mut_ptr());
        self.hold.keep(ch);
        self.door.dispatch::<Completed<W, H>, _>(handler, |door| {
            let lease = door.lend_booked(lent)?;
            let (cb, arg) = (arrived::<W, T, H, N>, door.context(&lease));
            // SAFETY: the channel and its descriptor are live, since `ch` borrows them; the
            // callback is this table's; the rest by this function's contract.
            let code = unsafe { lib.spdk_bdev_read_blocks(d, c, to, at.offset, at.count, cb, arg) };
            door.settle_booked(lease, code)
        })
    }

    /// Writes `at.count` blocks at `at.offset` from `lent`. As [`read`](Self::read).
    ///
    /// # Errors
    ///
    /// As [`read`](Self::read)'s.
    ///
    /// # Safety
    ///
    /// As [`read`](Self::read)'s.
    #[track_caller]
    pub unsafe fn write<L>(
        &mut self,
        lib: &Bound<W, L>,
        ch: &IoChannel<W>,
        at: Span,
        mut lent: T,
        handler: &mut H,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_bdev_write_blocks>,
        T: IoBuffer,
    {
        let (d, c, from) = (ch.desc().as_ptr(), ch.as_ptr(), lent.as_mut_ptr());
        self.hold.keep(ch);
        self.door.dispatch::<Completed<W, H>, _>(handler, |door| {
            let lease = door.lend_booked(lent)?;
            let (cb, arg) = (arrived::<W, T, H, N>, door.context(&lease));
            // SAFETY: as `read`'s.
            let code =
                unsafe { lib.spdk_bdev_write_blocks(d, c, from, at.offset, at.count, cb, arg) };
            door.settle_booked(lease, code)
        })
    }

    /// Asks the bdev to make the blocks durable; `lent` is what the handler is given back,
    /// booked from the submit to the completion as a read's buffer is, and handed back
    /// unposted if the bdev refuses. Where the device has no volatile write cache the bdev
    /// layer answers the flush itself, with no word from the device: the mark then means "the
    /// flush was answered" (a flush lends the device no memory).
    ///
    /// # Errors
    ///
    /// As [`read`](Self::read)'s.
    ///
    /// # Safety
    ///
    /// `lib` is of the queue's world and `ch` is a channel the queue's thread got.
    #[track_caller]
    pub unsafe fn flush<L>(
        &mut self,
        lib: &Bound<W, L>,
        ch: &IoChannel<W>,
        at: Span,
        lent: T,
        handler: &mut H,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_bdev_flush_blocks>,
        T: Booked,
    {
        let (d, c) = (ch.desc().as_ptr(), ch.as_ptr());
        self.hold.keep(ch);
        self.door.dispatch::<Completed<W, H>, _>(handler, |door| {
            let lease = door.lend_booked(lent)?;
            let (cb, arg) = (arrived::<W, T, H, N>, door.context(&lease));
            // SAFETY: as `read`'s.
            let code = unsafe { lib.spdk_bdev_flush_blocks(d, c, at.offset, at.count, cb, arg) };
            door.settle_booked(lease, code)
        })
    }

    /// Polls the thread (`spdk_thread_poll`, at most `most` messages, 0 for the library's
    /// own batch): the handler runs once for each request that has ended, inside this call.
    /// Everything else the thread has due runs too: its messages, its pollers, the events of
    /// its descriptors. It answers what the poll did.
    ///
    /// # Panics
    ///
    /// With the handler's own panic, after the library has returned.
    ///
    /// # Safety
    ///
    /// `lib` is of the queue's world, and every other callback due on the thread is sound to
    /// run now.
    #[track_caller]
    pub unsafe fn poll<L>(&mut self, lib: &Bound<W, L>, most: u32, handler: &mut H) -> i32
    where
        L: Binds<spdk_thread_poll>,
    {
        let thread = self.thread.as_ptr();
        self.door.dispatch::<Completed<W, H>, _>(handler, |_| {
            // SAFETY: the thread is live and current, by `new`'s contract.
            unsafe { lib.spdk_thread_poll(thread, most, 0) }
        })
    }

    /// Ends the queue with its handler: the thread is polled until every request out has
    /// come back, each given to the handler. It answers the ledger.
    ///
    /// # Panics
    ///
    /// With the handler's own panic.
    pub fn close(mut self, handler: &mut H) -> Ledger {
        let drain = Drain {
            thread: self.thread,
            poll: &self.poll,
            made_by: self.made_by,
        };
        self.door
            .close::<Completed<W, H>>(handler, |door| drain.run(door), |lent, _| drop(lent))
        // The queue's drop then finds nothing out, and frees what the trampolines held.
    }

    /// The adapter, asked for by name: completions are kept for [`next`](BlockQueue::next).
    #[must_use]
    pub fn into_polled(self) -> BlockQueue<W, T, Polled, N> {
        self.reshaped()
    }
}

impl<W: World, T, const N: usize> BlockQueue<W, T, Polled, N> {
    /// The queue of `thread`'s block requests as a queue of completions: what
    /// `BlockQueue::new(..).into_polled()` makes, for a program that has no handler to name.
    ///
    /// # Safety
    ///
    /// As [`new`](BlockQueue::new)'s.
    pub unsafe fn polled<L>(
        lib: &Bound<W, L>,
        thread: NonNull<abi::spdk_thread>,
        store: Leases<T, N, bool>,
    ) -> Self
    where
        L: Binds<spdk_bdev_free_io> + Binds<spdk_thread_poll>,
    {
        Self::make(lib, thread, store)
    }

    /// Reads into `lent`, which is the device's until [`next`](Self::next) hands it back.
    ///
    /// # Errors
    ///
    /// As the inline queue's `read`.
    ///
    /// # Safety
    ///
    /// As the inline queue's `read`.
    #[track_caller]
    pub unsafe fn read<L>(
        &mut self,
        lib: &Bound<W, L>,
        ch: &IoChannel<W>,
        at: Span,
        mut lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_bdev_read_blocks>,
        T: IoBuffer,
    {
        let (d, c, to) = (ch.desc().as_ptr(), ch.as_ptr(), lent.as_mut_ptr());
        self.hold.keep(ch);
        self.door.turn(|door| {
            let lease = door.lend_booked(lent)?;
            let (cb, arg) = (queued::<W, T, N>, door.context(&lease));
            // SAFETY: as the inline queue's.
            let code = unsafe { lib.spdk_bdev_read_blocks(d, c, to, at.offset, at.count, cb, arg) };
            door.settle_booked(lease, code)
        })
    }

    /// Writes from `lent`. As [`read`](Self::read).
    ///
    /// # Errors
    ///
    /// As the inline queue's `read`.
    ///
    /// # Safety
    ///
    /// As the inline queue's `read`.
    #[track_caller]
    pub unsafe fn write<L>(
        &mut self,
        lib: &Bound<W, L>,
        ch: &IoChannel<W>,
        at: Span,
        mut lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_bdev_write_blocks>,
        T: IoBuffer,
    {
        let (d, c, from) = (ch.desc().as_ptr(), ch.as_ptr(), lent.as_mut_ptr());
        self.hold.keep(ch);
        self.door.turn(|door| {
            let lease = door.lend_booked(lent)?;
            let (cb, arg) = (queued::<W, T, N>, door.context(&lease));
            // SAFETY: as the inline queue's.
            let code =
                unsafe { lib.spdk_bdev_write_blocks(d, c, from, at.offset, at.count, cb, arg) };
            door.settle_booked(lease, code)
        })
    }

    /// Asks the bdev to make the blocks durable. As the inline queue's `flush`.
    ///
    /// # Errors
    ///
    /// As the inline queue's `read`.
    ///
    /// # Safety
    ///
    /// As the inline queue's `flush`.
    #[track_caller]
    pub unsafe fn flush<L>(
        &mut self,
        lib: &Bound<W, L>,
        ch: &IoChannel<W>,
        at: Span,
        lent: T,
    ) -> Result<(), SubmitError<T>>
    where
        L: Binds<spdk_bdev_flush_blocks>,
        T: Booked,
    {
        let (d, c) = (ch.desc().as_ptr(), ch.as_ptr());
        self.hold.keep(ch);
        self.door.turn(|door| {
            let lease = door.lend_booked(lent)?;
            let (cb, arg) = (queued::<W, T, N>, door.context(&lease));
            // SAFETY: as the inline queue's.
            let code = unsafe { lib.spdk_bdev_flush_blocks(d, c, at.offset, at.count, cb, arg) };
            door.settle_booked(lease, code)
        })
    }

    /// Polls the thread: the completions it finds are kept for [`next`](Self::next).
    ///
    /// # Safety
    ///
    /// As the inline queue's `poll`.
    #[track_caller]
    pub unsafe fn poll<L>(&mut self, lib: &Bound<W, L>, most: u32) -> i32
    where
        L: Binds<spdk_thread_poll>,
    {
        let thread = self.thread.as_ptr();
        // SAFETY: the thread is live and current, by `new`'s contract.
        self.door
            .turn(|_| unsafe { lib.spdk_thread_poll(thread, most, 0) })
    }

    /// The oldest completion not yet taken: what was lent, and whether its request succeeded.
    #[inline]
    #[expect(
        clippy::should_implement_trait,
        reason = "polled between takes: no iterator"
    )]
    pub fn next(&mut self) -> Option<(T, bool)> {
        self.door.next()
    }
}

impl<W: World, T, D: Delivery, const N: usize> Drop for BlockQueue<W, T, D, N> {
    fn drop(&mut self) {
        self.end_now();
    }
}

impl<W: World, T, D: Delivery, const N: usize> BlockQueue<W, T, D, N> {
    /// Ends the queue as its drop does, and answers the final [`Ledger`]: the thread is
    /// polled until every request out has come back, no handler runs, and each lent value is
    /// dropped, counted `abandoned`.
    pub fn finish(self) -> Ledger {
        let mut this = ManuallyDrop::new(self);
        this.end_now();
        let ledger = this.door.ledger();
        // SAFETY: `this` is never used or dropped again, so each field that holds something
        // is moved out and dropped once; the anchor was freed by the end, or is kept.
        drop(unsafe { ptr::read(&raw const this.door) });
        // SAFETY: as above.
        drop(unsafe { ptr::read(&raw const this.poll) });
        ledger
    }

    fn end_now(&mut self) {
        let drain = Drain {
            thread: self.thread,
            poll: &self.poll,
            made_by: self.made_by,
        };
        if self
            .door
            .end(|| drain.run(&self.door), |lent, _| drop(lent))
        {
            // SAFETY: the queue has ended, so no request of its is out and no trampoline
            // reads the anchor again; a drop runs once. A queue whose end was refused keeps
            // it, as its storage keeps the slots.
            unsafe { self.hold.free() };
        }
    }
}

impl<W: World, T, D: Delivery, const N: usize> fmt::Debug for BlockQueue<W, T, D, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BlockQueue")
            .field("thread", &self.thread)
            .field("outstanding", &self.door.outstanding())
            .finish_non_exhaustive()
    }
}

impl<W: World, T, D: Delivery, const N: usize> Completes for BlockQueue<W, T, D, N> {
    type Lent = T;
    type Status = bool;
    type Delivery = D;
    fn outstanding(&self) -> u32 {
        BlockQueue::outstanding(self)
    }
}

impl<W: World, L, T, H, const N: usize> Dispatches<Bound<W, L>, H>
    for BlockQueue<W, T, Inline<H>, N>
where
    L: Binds<spdk_thread_poll>,
    H: FnMut(T, bool, &mut WithinThread<'_, W, T, N>),
{
    unsafe fn dispatch(&mut self, lib: &Bound<W, L>, handler: &mut H) -> i32 {
        // SAFETY: by this function's contract, which is `poll`'s.
        unsafe { self.poll(lib, 0, handler) }
    }
}

impl<W: World, L, T, const N: usize> Yields<Bound<W, L>> for BlockQueue<W, T, Polled, N>
where
    L: Binds<spdk_thread_poll>,
{
    unsafe fn poll(&mut self, lib: &Bound<W, L>) -> i32 {
        // SAFETY: by this function's contract, which is the queue's `poll`'s.
        unsafe { BlockQueue::<W, T, Polled, N>::poll(self, lib, 0) }
    }
    fn next(&mut self) -> Option<(T, bool)> {
        BlockQueue::<W, T, Polled, N>::next(self)
    }
}
