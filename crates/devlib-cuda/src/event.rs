//! An event, owned and counted: [`Event`]; and the stream's completion word, written and waited
//! on by [`write_word`], [`write_word_unordered`] and [`wait_word`].

use core::ffi::c_uint;
use core::fmt;
use core::ptr;

use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi::{self, CUresult};
use crate::catalogue::{
    Bound, cuEventCreate, cuEventDestroy_v2, cuEventQuery, cuEventRecord, cuEventSynchronize,
    cuStreamWaitValue64_v2, cuStreamWriteValue64_v2,
};
use crate::context::Context;
use crate::error::{CallError, DestroyError, check};

/// The created event an [`Event`] counts, with the count it holds of its context.
struct Created<W: World> {
    raw: abi::CUevent,
    destroy: Bound<W, One<cuEventDestroy_v2>>,
    context: Context<W>,
}

// SAFETY: an event may be recorded, queried and destroyed from any thread; `Created` is
// reached only through its `Counted`, which shares it read-only and destroys it once.
unsafe impl<W: World> Send for Created<W> {}
// SAFETY: as above: `&Created` only reads the handle.
unsafe impl<W: World> Sync for Created<W> {}

impl<W: World> Undo for Created<W> {
    const WHAT: &str = "CUevent";
    type World = W;
    fn world(&self) -> &W {
        self.destroy.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the event is live and its last count is going; this process created it. A
        // record still queued completes first: the driver frees the event after it.
        let code = unsafe { self.destroy.always().cuEventDestroy_v2(self.raw) };
        Undone::by_code(code.0)
    }
}

/// An event of a context, owned and counted: destroyed when its last count is dropped.
///
/// An event is a mark queued on a stream ([`record`](Self::record)): it is complete when the
/// work queued before it is. It is the host's word that a stream's work is over, and what one
/// stream waits on another by (`cuStreamWaitEvent`). It holds a count of its [`Context`];
/// `Clone` adds a count. A drop in a forked child calls nothing.
pub struct Event<W: World> {
    counted: Counted<Created<W>>,
}

impl<W: World> Event<W> {
    /// Creates an event in `context`, with `flags` (`DISABLE_TIMING` makes a record cheaper),
    /// holding a count of the context.
    ///
    /// # Errors
    ///
    /// `NOT_PERMITTED` in a process that did not retain the context (a forked child), and no
    /// call is made; otherwise the push's refusal, or the creation's (`OUT_OF_MEMORY`,
    /// `INVALID_VALUE` for unknown flags).
    #[track_caller]
    pub fn new<T>(
        lib: &Bound<W, T>,
        context: &Context<W>,
        flags: abi::CUevent_flags,
    ) -> Result<Self, CallError>
    where
        T: Binds<cuEventCreate> + Binds<cuEventDestroy_v2>,
    {
        let Some(creator) = Creator::over(lib.world(), [context.creator()]) else {
            return Err(CallError {
                entry: cuEventCreate::ENTRY,
                code: CUresult::NOT_PERMITTED,
            });
        };
        let _current = context.current()?;
        let mut raw = ptr::null_mut();
        // SAFETY: the context is current on this thread, and `raw` is valid for the write.
        let code = unsafe { lib.cuEventCreate(&raw mut raw, flags.0) };
        check(cuEventCreate::ENTRY, code)?;
        Ok(Self {
            counted: Counted::with_creator(
                Created {
                    raw,
                    destroy: lib.only::<cuEventDestroy_v2>(),
                    context: context.clone(),
                },
                creator,
            ),
        })
    }

    /// Queues the event on `stream`: complete once the work queued there before it is. A
    /// second record moves the mark.
    ///
    /// # Errors
    ///
    /// The driver's refusal, or the error of earlier work on the stream.
    ///
    /// # Safety
    ///
    /// `stream` is live and of the event's context (or 0, the context's default stream), and
    /// the calling process created the event and the stream: in a forked child a record
    /// answers `SUCCESS` and the parent's stream never runs again.
    #[track_caller]
    pub unsafe fn record<T>(
        &self,
        lib: &Bound<W, T>,
        stream: abi::CUstream,
    ) -> Result<(), CallError>
    where
        T: Binds<cuEventRecord>,
    {
        // SAFETY: the event is live (this value holds a count); the stream is the caller's
        // contract.
        let code = unsafe { lib.cuEventRecord(self.counted.raw, stream) };
        check(cuEventRecord::ENTRY, code)
    }

    /// Whether the work before the last record is over: `true` once it is, and for an event
    /// never recorded.
    ///
    /// # Errors
    ///
    /// The driver's refusal, or the error of earlier work.
    #[track_caller]
    pub fn is_complete<T>(&self, lib: &Bound<W, T>) -> Result<bool, CallError>
    where
        T: Binds<cuEventQuery>,
    {
        // SAFETY: the event is live: this value holds a count.
        let code = unsafe { lib.cuEventQuery(self.counted.raw) };
        if code == CUresult::NOT_READY {
            return Ok(false);
        }
        check(cuEventQuery::ENTRY, code).map(|()| true)
    }

    /// Waits until the work before the last record is over.
    ///
    /// # Errors
    ///
    /// The driver's refusal, or the error of earlier work.
    #[track_caller]
    pub fn synchronize<T>(&self, lib: &Bound<W, T>) -> Result<(), CallError>
    where
        T: Binds<cuEventSynchronize>,
    {
        // SAFETY: the event is live: this value holds a count.
        let code = unsafe { lib.cuEventSynchronize(self.counted.raw) };
        check(cuEventSynchronize::ENTRY, code)
    }

    /// The event, for the calls not wrapped here (`cuStreamWaitEvent`). Never pass it to
    /// `cuEventDestroy`: drop the `Event` instead.
    #[must_use]
    pub fn as_raw(&self) -> abi::CUevent {
        self.counted.raw
    }

    /// The context the event is in.
    #[must_use]
    pub fn context(&self) -> &Context<W> {
        &self.counted.context
    }

    /// How many counts are held, this one included.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// The process that made it: the one whose last count undoes it, and the one that may
    /// make anything over it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// Destroys the event now.
    ///
    /// # Errors
    ///
    /// [`DestroyError`], with the event back: another count is held, this is a forked child, or
    /// the driver refused.
    #[track_caller]
    pub fn destroy(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|created| {
                // SAFETY: the event is live and this is its last count; on success it is not
                // used again.
                let code = unsafe { created.destroy.cuEventDestroy_v2(created.raw) };
                check(cuEventDestroy_v2::ENTRY, code)
            })
            .map_err(|(counted, why)| DestroyError::of(why, counted, |counted| Self { counted }))
    }
}

impl<W: World> Clone for Event<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Event<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Event")
            .field("raw", &self.counted.raw)
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}

/// Queues a write of `value` to the 64-bit word at `addr`, after a memory barrier.
///
/// Every write of the work queued before it is seen, at system scope, before the word is:
/// this is the stream's completion word another device or the host may wait on.
///
/// # Errors
///
/// The driver's refusal (`NOT_SUPPORTED` where the device cannot write a word from a stream),
/// or the error of earlier work.
///
/// # Safety
///
/// `stream` is live and its context current, in the process that created the stream (never a
/// forked child, where the call may answer `SUCCESS` and stall the parent's stream). `addr` is
/// a device address of 8 bytes, aligned,
/// mapped for the device (device memory, or host memory registered or allocated with
/// `DEVICEMAP`), and stays so until the write is known done.
#[track_caller]
pub unsafe fn write_word<W: World, T>(
    lib: &Bound<W, T>,
    stream: abi::CUstream,
    addr: abi::CUdeviceptr,
    value: u64,
) -> Result<(), CallError>
where
    T: Binds<cuStreamWriteValue64_v2>,
{
    let flags = abi::CUstreamWriteValue_flags::DEFAULT;
    // SAFETY: the caller's contract.
    let code = unsafe { lib.cuStreamWriteValue64_v2(stream, addr, value, flags.0) };
    check(cuStreamWriteValue64_v2::ENTRY, code)
}

/// As [`write_word`], with no memory barrier (`NO_MEMORY_BARRIER`): the word may be seen before
/// the work queued before it. It is no completion word: a reader of it has no ordering with
/// that work's writes.
///
/// # Errors
///
/// As [`write_word`].
///
/// # Safety
///
/// As [`write_word`].
#[track_caller]
pub unsafe fn write_word_unordered<W: World, T>(
    lib: &Bound<W, T>,
    stream: abi::CUstream,
    addr: abi::CUdeviceptr,
    value: u64,
) -> Result<(), CallError>
where
    T: Binds<cuStreamWriteValue64_v2>,
{
    let flags = abi::CUstreamWriteValue_flags::NO_MEMORY_BARRIER;
    // SAFETY: the caller's contract.
    let code = unsafe { lib.cuStreamWriteValue64_v2(stream, addr, value, flags.0) };
    check(cuStreamWriteValue64_v2::ENTRY, code)
}

/// Queues a wait: the stream holds until the 64-bit word at `addr` meets `value` by `compare`
/// (`GEQ`, `EQ`, `AND`, `NOR`; with `FLUSH`, another device's writes are made visible first).
///
/// # Errors
///
/// As [`write_word`].
///
/// # Safety
///
/// As [`write_word`]; and something will write the word, or the stream holds for good.
#[track_caller]
pub unsafe fn wait_word<W: World, T>(
    lib: &Bound<W, T>,
    stream: abi::CUstream,
    addr: abi::CUdeviceptr,
    value: u64,
    compare: abi::CUstreamWaitValue_flags,
) -> Result<(), CallError>
where
    T: Binds<cuStreamWaitValue64_v2>,
{
    let flags: c_uint = compare.0;
    // SAFETY: the caller's contract.
    let code = unsafe { lib.cuStreamWaitValue64_v2(stream, addr, value, flags) };
    check(cuStreamWaitValue64_v2::ENTRY, code)
}
