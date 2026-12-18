//! A thread's channel to an open block device, owned: [`IoChannel`], declared by an
//! [`IoChannelSpec`].

use core::fmt;
use core::marker::PhantomData;
use core::ptr::NonNull;
use std::io;

use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::bdev_desc::BdevDesc;
use crate::catalogue::{Bound, spdk_bdev_get_io_channel, spdk_put_io_channel};
use crate::error::{CreateError, DestroyError, ended, forked, unexplained};

/// A channel, declared: the descriptor it is a channel of.
pub struct IoChannelSpec<'d, W: World> {
    /// The open bdev; the channel holds a count of it.
    pub desc: &'d BdevDesc<W>,
}

impl<W: World> Clone for IoChannelSpec<'_, W> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<W: World> Copy for IoChannelSpec<'_, W> {}

impl<W: World> fmt::Debug for IoChannelSpec<'_, W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IoChannelSpec")
            .field("desc", &self.desc)
            .finish()
    }
}

/// The channel an [`IoChannel`] counts.
struct Got<W: World> {
    raw: NonNull<abi::spdk_io_channel>,
    put: Bound<W, One<spdk_put_io_channel>>,
    desc: BdevDesc<W>,
}

// SAFETY: `Got` is reached only through its `Counted`, held by `IoChannel`s, which are neither
// `Send` nor `Sync`: every count stays on the OS thread that got it, and the undo runs there.
unsafe impl<W: World> Send for Got<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Got<W> {}

impl<W: World> Undo for Got<W> {
    const WHAT: &str = "spdk_io_channel";
    type World = W;
    fn world(&self) -> &W {
        self.put.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the channel is live and its last count is going: no queue that submitted on
        // it is left (each holds a count); by `new`'s contract the thread is the channel's and
        // no request of the raw rows is out on it.
        unsafe { self.put.always().spdk_put_io_channel(self.raw.as_ptr()) };
        Undone::Done
    }
}

/// A channel to an open bdev, owned and counted: put back when its last count is dropped.
///
/// | At the last count's drop | What happens |
/// |---|---|
/// | in the process that got it | `spdk_put_io_channel`; the call is told to the world and always made. SPDK releases the channel in a later poll of the thread, never inside the drop |
/// | in a forked child | nothing |
///
/// It holds a count of its [`BdevDesc`], so the descriptor is closed after its channels are
/// put. A [`BlockQueue`](crate::BlockQueue) holds a count of each channel it submits on, so no
/// channel is put while a request of the queue is out on it. `Clone` adds a count.
///
/// A channel belongs to the `spdk_thread` that got it, as its descriptor does, and the type
/// holds the OS thread: it is neither `Send` nor `Sync`.
///
/// ```compile_fail,E0277
/// fn sent<W: worldports::World + Send + Sync + 'static>(ch: devlib_spdk::IoChannel<W>) {
///     std::thread::spawn(move || drop(ch));
/// }
/// ```
///
/// **What the drop leaves to a poll.** The put only counts the channel down and sends its
/// thread a message; the channel is released when a later poll runs that message. So a
/// channel may be dropped inside a callback that a poll of its thread is running, and the
/// descriptor may be closed straight after it. What must not be is a request still out on the
/// channel, or finished and not yet freed: `spdk_bdev_free_io` gives a request back through
/// its channel. A [`BlockQueue`](crate::BlockQueue) holds that: it counts each channel it
/// submits on and frees each finished request itself. For a request submitted with the raw
/// rows, [`new`](Self::new)'s contract asks for it. A thread that is told to exit goes on
/// answering "not exited" until that message has run.
pub struct IoChannel<W: World> {
    counted: Counted<Got<W>>,
    thread: PhantomData<*const ()>,
}

impl<W: World> IoChannel<W> {
    /// Gets the calling thread's channel to the bdev `spec` names, holding a count of it.
    ///
    /// # Errors
    ///
    /// `EPERM` in a process that did not open the descriptor (a forked child), and no call is
    /// made; otherwise the library's failure, which has no reason ([`CreateError`]): no memory
    /// for the channel, or the bdev's own module could not make its part. The spec comes back
    /// in the error.
    ///
    /// # Safety
    ///
    /// `lib` is of the world the descriptor was opened in, and the calling OS thread's
    /// current `spdk_thread` is the one that opened it. Whenever the channel is used, and
    /// when its last count is dropped, that thread is current on this OS thread, and at that
    /// drop no request submitted on the channel with the raw rows is still out, or finished
    /// and not yet freed (`spdk_bdev_free_io`).
    #[track_caller]
    pub unsafe fn new<'d, T>(
        lib: &Bound<W, T>,
        spec: IoChannelSpec<'d, W>,
    ) -> Result<Self, CreateError<IoChannelSpec<'d, W>>>
    where
        T: Binds<spdk_bdev_get_io_channel> + Binds<spdk_put_io_channel>,
    {
        let Some(creator) = Creator::over(lib.world(), [spec.desc.creator()]) else {
            return Err(CreateError {
                entry: spdk_bdev_get_io_channel::ENTRY,
                spec,
                source: forked(),
            });
        };
        // SAFETY: the descriptor is open, since the spec borrows its owner, and by this
        // function's contract the thread is right.
        let raw = unsafe { lib.spdk_bdev_get_io_channel(spec.desc.as_ptr()) };
        let Some(raw) = NonNull::new(raw) else {
            return Err(CreateError {
                entry: spdk_bdev_get_io_channel::ENTRY,
                spec,
                source: unexplained(),
            });
        };
        Ok(Self {
            counted: Counted::with_creator(
                Got {
                    raw,
                    put: lib.only::<spdk_put_io_channel>(),
                    desc: spec.desc.clone(),
                },
                creator,
            ),
            thread: PhantomData,
        })
    }

    /// The descriptor the channel is of.
    #[must_use]
    pub fn desc(&self) -> &BdevDesc<W> {
        &self.counted.desc
    }

    /// The raw channel, never null, for submitting. Never pass it to `spdk_put_io_channel`:
    /// drop the `IoChannel` instead.
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::spdk_io_channel {
        self.counted.raw.as_ptr()
    }

    /// How many counts are held: this one, its clones, and the queues that submitted on it.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// The process that got it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// Gives the channel up without putting it back, for a program that does so itself, with
    /// the count of its descriptor: put the channel before that count is dropped.
    ///
    /// # Errors
    ///
    /// `EBUSY` while a clone or a queue holds a count, `EPERM` in a forked child: the channel
    /// comes back.
    pub fn into_raw(self) -> Result<(*mut abi::spdk_io_channel, BdevDesc<W>), DestroyError<Self>> {
        let (raw, desc) = (self.as_ptr(), self.desc().clone());
        self.counted
            .end(|_| Ok::<(), io::Error>(()))
            .map(|()| (raw, desc))
            .map_err(|(counted, why)| {
                ended(
                    spdk_put_io_channel::ENTRY,
                    Self {
                        counted,
                        thread: PhantomData,
                    },
                    why,
                )
            })
    }
}

impl<W: World> Clone for IoChannel<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
            thread: PhantomData,
        }
    }
}

impl<W: World> fmt::Debug for IoChannel<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IoChannel")
            .field("raw", &self.counted.raw)
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}
