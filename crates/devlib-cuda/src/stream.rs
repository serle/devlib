//! A stream whose host functions are leases, owned: [`Stream`].
//!
//! A CUDA stream is a queue of work for the device. Two rows put a function of the program's
//! into that queue (`cuLaunchHostFunc`, `cuStreamAddCallback`), and the library calls it when
//! the stream reaches it: once, on a thread of its own, at a time the program does not
//! choose. What the function is handed must therefore live until then, whatever the program
//! does meanwhile, the stream's own destroy included: work still queued runs after it.
//!
//! [`Stream`] holds that together. A call takes its value by value and keeps it in a
//! `'static` [`SharedLeases`]; the library's thread ends the lease and hands the value to
//! the handler there ([`Concurrent`]), or leaves it for the program to take with
//! [`next`](Stream::next) ([`Polled`]).

use core::ffi::{c_uint, c_void};
use core::fmt;
use core::marker::PhantomData;

use devlib::lease::{
    Completes, Concurrent, Delivery, Ledger, Polled, SharedDoor, SharedLeases, SubmitError,
    arrived_concurrent, queued_concurrent,
};
use devlib::{Binds, One};
use worldports::{Os, Pid, World};

use crate::abi::{self, CUresult};
use crate::catalogue::{
    Bound, cuLaunchHostFunc, cuStreamAddCallback, cuStreamCreate, cuStreamDestroy_v2,
    cuStreamSynchronize,
};

/// A stream that could not be created: the library's answer.
#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    /// `cuStreamCreate` answered `code`.
    #[error("cuda.cuStreamCreate failed: {code:?}")]
    Refused {
        /// The library's answer.
        code: CUresult,
    },
    /// The table has had an owner already: the library may still hold that one's contexts.
    #[error("the lease table already has, or had, an owner")]
    Claimed,
}

/// A stream, and every value handed to the functions queued on it.
///
/// `T` is what a call lends, `N` how many may be queued at once, and `D` when the program's
/// code runs for a completion: [`Concurrent<H>`] from [`new`](Self::new), where the handler
/// `H` runs on the library's thread, concurrently with the program; [`Polled`] from
/// [`polled`](Self::polled), where the program takes values with [`next`](Self::next) and
/// nothing of its own runs on the library's thread.
///
/// What a drop does:
///
/// - **The drop destroys the stream, and the work still queued runs afterwards,** its host
///   functions included: that is the library's rule. The leases are in a `'static` table for
///   that reason, and a handler still runs for each, with one exception: a function queued
///   with `host` never runs once the context has an error ([`sweep`](Self::sweep) takes
///   those values back). A polled stream's completions that arrive after the drop stay in
///   the table, untaken.
/// - A forked child's drop calls nothing: the stream is its parent's.
/// - The drop's call is told to the world and always made.
pub struct Stream<W: World, T: 'static, D: Delivery, const N: usize> {
    raw: abi::CUstream,
    lib: Bound<W, One<cuStreamDestroy_v2>>,
    door: SharedDoor<T, N, CUresult>,
    /// The process that created the stream: a forked child does not destroy it.
    made_by: Pid,
    delivery: PhantomData<D>,
}

// SAFETY: a stream may be used from any thread that has its context current, and the value
// is its one owner; what is lent crosses to the library's thread, so it is `Send`.
unsafe impl<W: World, T: Send, D: Delivery, const N: usize> Send for Stream<W, T, D, N> {}

/// The function `cuLaunchHostFunc` is given for a concurrent stream.
unsafe extern "C" fn host_arrived<T, H, const N: usize>(context: *mut c_void)
where
    H: Fn(T, CUresult) + Sync,
{
    // SAFETY: `context` is the context a call of a stream of these types gave the library.
    unsafe { arrived_concurrent::<H, T, CUresult, N>(context, CUresult::SUCCESS) };
}

/// The function `cuLaunchHostFunc` is given for a polled stream.
unsafe extern "C" fn host_queued<T, const N: usize>(context: *mut c_void) {
    // SAFETY: as `host_arrived`'s.
    unsafe { queued_concurrent::<T, CUresult, N>(context, CUresult::SUCCESS) };
}

/// The callback `cuStreamAddCallback` is given for a concurrent stream.
unsafe extern "C" fn callback_arrived<T, H, const N: usize>(
    _: abi::CUstream,
    status: CUresult,
    context: *mut c_void,
) where
    H: Fn(T, CUresult) + Sync,
{
    // SAFETY: `context` is the context a call of a stream of these types gave the library.
    unsafe { arrived_concurrent::<H, T, CUresult, N>(context, status) };
}

/// The callback `cuStreamAddCallback` is given for a polled stream.
unsafe extern "C" fn callback_queued<T, const N: usize>(
    _: abi::CUstream,
    status: CUresult,
    context: *mut c_void,
) {
    // SAFETY: as `callback_arrived`'s.
    unsafe { queued_concurrent::<T, CUresult, N>(context, status) };
}

impl<W: World, T: Send, D: Delivery, const N: usize> Stream<W, T, D, N> {
    fn make<L>(
        lib: &Bound<W, L>,
        flags: c_uint,
        claim: impl FnOnce() -> Option<SharedDoor<T, N, CUresult>>,
    ) -> Result<Self, StreamError>
    where
        L: Binds<cuStreamCreate> + Binds<cuStreamDestroy_v2>,
    {
        let mut raw: abi::CUstream = core::ptr::null_mut();
        // SAFETY: a context is current, by the constructors' contract, and `raw` is valid
        // for the write.
        let code = unsafe { lib.cuStreamCreate(&raw mut raw, flags) };
        if code != CUresult::SUCCESS {
            return Err(StreamError::Refused { code });
        }
        let lib = lib.only::<cuStreamDestroy_v2>();
        // The table is claimed last: a refused create leaves it for another stream.
        let Some(door) = claim() else {
            // SAFETY: the stream was created above, and nothing was queued on it.
            let _code = unsafe { lib.always().cuStreamDestroy_v2(raw) };
            return Err(StreamError::Claimed);
        };
        Ok(Self {
            raw,
            made_by: lib.world().os().getpid(),
            lib,
            door,
            delivery: PhantomData,
        })
    }

    /// Takes back every value still queued, once the library will run none of their
    /// functions: each is given to `each`, and counted `abandoned` in the ledger.
    ///
    /// A function queued with `host` is not called where the context has an error before
    /// the stream reaches it (`cuLaunchHostFunc` says so; `after`'s is called even then).
    /// Without this its value would stay in the table for the life of the process, and the
    /// table would end up answering `Full`.
    ///
    /// # Safety
    ///
    /// Nothing queued on the stream runs from here on: its context is destroyed, or the
    /// library has answered an error for the context that it does not recover from. A
    /// function the library called all the same would be handed a value lent later.
    pub unsafe fn sweep(&mut self, each: impl FnMut(T)) {
        // SAFETY: by this function's contract, the library ends none of the leases out.
        unsafe { self.door.sweep(each) };
    }

    /// The raw stream, for the rows not wrapped here (a copy, a launch, a wait). Never pass
    /// it to `cuStreamDestroy_v2`, nor to the two rows that queue a function: drop the
    /// stream, and call [`host`](Self::host).
    #[must_use]
    pub fn as_raw(&self) -> abi::CUstream {
        self.raw
    }

    /// How many calls are queued and not yet reached.
    #[must_use]
    pub fn outstanding(&self) -> u32 {
        self.door.outstanding()
    }

    /// What became of every lease so far.
    #[must_use]
    pub fn ledger(&self) -> Ledger {
        self.door.ledger()
    }

    /// Waits until the stream is empty: every function queued so far has run. It answers
    /// what `cuStreamSynchronize` did.
    ///
    /// # Panics
    ///
    /// With a handler's panic, raised on the library's thread and resumed here.
    ///
    /// # Safety
    ///
    /// `lib` is of the stream's world, and the stream's context is current.
    pub unsafe fn synchronize<L>(&mut self, lib: &Bound<W, L>) -> CUresult
    where
        L: Binds<cuStreamSynchronize>,
    {
        // SAFETY: the stream is live, and its context is current.
        let code = unsafe { lib.cuStreamSynchronize(self.raw) };
        self.door.resurface();
        code
    }

    /// Lends `lent` and queues `function` with its lease as the context.
    fn queue(
        &mut self,
        lent: T,
        submit: impl FnOnce(abi::CUstream, *mut c_void) -> CUresult,
    ) -> Result<(), SubmitError<T>> {
        self.door.resurface();
        let lease = self.door.lend(lent)?;
        let context = self.door.context(&lease);
        let code = submit(self.raw, context);
        self.door.settle(lease, code.0.cast_signed())
    }
}

impl<W: World, T: Send, H, const N: usize> Stream<W, T, Concurrent<H>, N>
where
    H: Fn(T, CUresult) + Sync + 'static,
{
    /// Creates a stream whose queued calls end in `handler`, on a thread of the library's.
    ///
    /// The handler is given what the call lent, and `SUCCESS` or the error of the work
    /// queued before it. It runs concurrently with the program, so it is `Fn` and `Sync`;
    /// it must not call the library (CUDA forbids that inside a host function).
    ///
    /// # Errors
    ///
    /// [`StreamError`]: the library's answer, or a table that has had an owner.
    ///
    /// # Safety
    ///
    /// A context is current, now and whenever the stream is used or dropped, and `lib` is
    /// of the world it was made in.
    pub unsafe fn new<L>(
        lib: &Bound<W, L>,
        flags: c_uint,
        table: &'static SharedLeases<T, N, CUresult>,
        handler: &'static H,
    ) -> Result<Self, StreamError>
    where
        L: Binds<cuStreamCreate> + Binds<cuStreamDestroy_v2>,
    {
        Self::make(lib, flags, || SharedDoor::new(table, handler))
    }

    /// Makes the stream a polled one: from here nothing of the program's runs on the
    /// library's thread, and each value comes back from [`next`](Stream::next), those
    /// queued before the change included. A handler the library's thread has already
    /// entered runs to its end. There is no way back: the functions already queued were
    /// given this handler's type.
    ///
    /// ```compile_fail,E0599
    /// # fn f(s: devlib_cuda::Stream<worldports_host::Host, u32, devlib::lease::Concurrent<fn(u32, devlib_cuda::abi::CUresult)>, 4>) {
    /// let polled = s.into_polled();
    /// let back = polled.into_concurrent();
    /// # }
    /// ```
    #[must_use]
    pub fn into_polled(mut self) -> Stream<W, T, Polled, N> {
        self.door.stop_handler();
        let this = core::mem::ManuallyDrop::new(self);
        // SAFETY: `this` is never dropped, so the field is read out of it once and the
        // stream has one owner still.
        let lib = unsafe { core::ptr::read(&raw const this.lib) };
        // SAFETY: as above.
        let door = unsafe { core::ptr::read(&raw const this.door) };
        Stream {
            raw: this.raw,
            lib,
            door,
            made_by: this.made_by,
            delivery: PhantomData,
        }
    }

    /// Queues a call of the handler with `lent` (`cuLaunchHostFunc`): it runs when the
    /// stream reaches it, with `SUCCESS`. Where the context fails first it never runs:
    /// see [`sweep`](Stream::sweep).
    ///
    /// # Errors
    ///
    /// [`SubmitError`], with `lent` handed back: `Full` where `N` are queued; `Refused` with
    /// the library's answer; `Poisoned` after a handler's panic.
    ///
    /// # Panics
    ///
    /// With a handler's panic, raised on the library's thread and resumed here.
    ///
    /// # Safety
    ///
    /// `lib` is of the stream's world, and the stream's context is current.
    pub unsafe fn host<L>(&mut self, lib: &Bound<W, L>, lent: T) -> Result<(), SubmitError<T>>
    where
        L: Binds<cuLaunchHostFunc>,
    {
        self.queue(lent, |stream, context| {
            // SAFETY: the stream is live; the context is a lease's, valid for the process.
            unsafe { lib.cuLaunchHostFunc(stream, Some(host_arrived::<T, H, N>), context) }
        })
    }

    /// As [`host`](Self::host), through `cuStreamAddCallback`: the handler is told whether
    /// the work before it failed, and runs even then.
    ///
    /// # Errors
    ///
    /// As [`host`](Self::host).
    ///
    /// # Panics
    ///
    /// As [`host`](Self::host).
    ///
    /// # Safety
    ///
    /// As [`host`](Self::host).
    pub unsafe fn after<L>(&mut self, lib: &Bound<W, L>, lent: T) -> Result<(), SubmitError<T>>
    where
        L: Binds<cuStreamAddCallback>,
    {
        self.queue(lent, |stream, context| {
            let callback = Some(callback_arrived::<T, H, N> as _);
            // SAFETY: the stream is live; the context is a lease's, valid for the process.
            unsafe { lib.cuStreamAddCallback(stream, callback, context, 0) }
        })
    }
}

impl<W: World, T: Send, const N: usize> Stream<W, T, Polled, N> {
    /// Creates a stream whose queued calls end as values: nothing of the program's runs on
    /// the library's thread, and [`next`](Self::next) takes what each call lent.
    ///
    /// A value taken back says that **all the work queued before its marker is done**: a copy
    /// into pinned memory queued before it can be read. It does not say the stream is idle:
    /// the value is handed over inside the library's host function, before that function
    /// returns, and work queued after the marker may already be running. To know the stream
    /// is idle, [`synchronize`](Stream::synchronize).
    ///
    /// # Errors
    ///
    /// As [`new`](Stream::new).
    ///
    /// # Safety
    ///
    /// As [`new`](Stream::new).
    pub unsafe fn polled<L>(
        lib: &Bound<W, L>,
        flags: c_uint,
        table: &'static SharedLeases<T, N, CUresult>,
    ) -> Result<Self, StreamError>
    where
        L: Binds<cuStreamCreate> + Binds<cuStreamDestroy_v2>,
    {
        Self::make(lib, flags, || SharedDoor::polled(table))
    }

    /// Queues a marker carrying `lent` (`cuLaunchHostFunc`): when the stream reaches it,
    /// `lent` can be taken with [`next`](Self::next), and everything queued before it is
    /// done ([`polled`](Self::polled) says what it does not mean).
    ///
    /// # Errors
    ///
    /// [`SubmitError`], with `lent` handed back: `Full`, or `Refused` with the library's
    /// answer.
    ///
    /// # Safety
    ///
    /// `lib` is of the stream's world, and the stream's context is current.
    pub unsafe fn host<L>(&mut self, lib: &Bound<W, L>, lent: T) -> Result<(), SubmitError<T>>
    where
        L: Binds<cuLaunchHostFunc>,
    {
        self.queue(lent, |stream, context| {
            // SAFETY: the stream is live; the context is a lease's, valid for the process.
            unsafe { lib.cuLaunchHostFunc(stream, Some(host_queued::<T, N>), context) }
        })
    }

    /// As [`host`](Self::host), through `cuStreamAddCallback`: the value comes back with
    /// the error of the work before it, where that failed.
    ///
    /// # Errors
    ///
    /// As [`host`](Self::host).
    ///
    /// # Safety
    ///
    /// As [`host`](Self::host).
    pub unsafe fn after<L>(&mut self, lib: &Bound<W, L>, lent: T) -> Result<(), SubmitError<T>>
    where
        L: Binds<cuStreamAddCallback>,
    {
        self.queue(lent, |stream, context| {
            let callback = Some(callback_queued::<T, N> as _);
            // SAFETY: the stream is live; the context is a lease's, valid for the process.
            unsafe { lib.cuStreamAddCallback(stream, callback, context, 0) }
        })
    }

    /// The oldest completion not yet taken: what a call lent, and `SUCCESS` or the error of
    /// the work before it. The work queued before its marker is done; the stream need not be
    /// idle ([`polled`](Self::polled)).
    #[expect(
        clippy::should_implement_trait,
        reason = "a stream is no iterator: completions keep arriving"
    )]
    pub fn next(&mut self) -> Option<(T, CUresult)> {
        self.door.next()
    }
}

impl<W: World, T: 'static, D: Delivery, const N: usize> Drop for Stream<W, T, D, N> {
    fn drop(&mut self) {
        // A forked child has no driver state: the stream is the parent's to destroy.
        if self.lib.world().os().getpid() != self.made_by {
            return;
        }
        // SAFETY: the stream is live, this is its one owner, and it is not used again. What
        // is still queued runs afterwards, into a table that lives for the process.
        let _code = unsafe { self.lib.always().cuStreamDestroy_v2(self.raw) };
    }
}

impl<W: World, T: 'static, D: Delivery, const N: usize> fmt::Debug for Stream<W, T, D, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stream")
            .field("raw", &self.raw)
            .field("door", &self.door)
            .finish_non_exhaustive()
    }
}

impl<W: World, T: Send, D: Delivery, const N: usize> Completes for Stream<W, T, D, N> {
    type Lent = T;
    type Status = CUresult;
    type Delivery = D;
    fn outstanding(&self) -> u32 {
        Stream::outstanding(self)
    }
}
