//! An open block device, owned: [`BdevDesc`], declared by a [`BdevDescSpec`].

use core::ffi::{CStr, c_void};
use core::fmt;
use core::marker::PhantomData;
use core::ptr::NonNull;
use std::io;

use devlib::errno::EOPNOTSUPP;
use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{Bound, spdk_bdev_close, spdk_bdev_open_ext, spdk_get_thread};
use crate::error::{CreateError, DestroyError, ended};

/// An open bdev, declared: its name, whether it is written, and who is told of its events.
#[derive(Clone, Copy, Debug)]
pub struct BdevDescSpec<'a> {
    /// The bdev's name, as its configuration gave it.
    pub name: &'a CStr,
    /// Whether the descriptor may write. A read-only one answers a write `-EBADF`.
    pub write: bool,
    /// What is told of the bdev's events, in a poll of the thread that opens.
    pub event: abi::spdk_bdev_event_cb_t,
    /// The word `event` is given.
    pub ctx: *mut c_void,
}

/// The open descriptor a [`BdevDesc`] counts.
struct Opened<W: World> {
    raw: NonNull<abi::spdk_bdev_desc>,
    close: Bound<W, One<spdk_bdev_close>>,
    current: Bound<W, One<spdk_get_thread>>,
}

// SAFETY: `Opened` is reached only through its `Counted`, held by `BdevDesc`s, which are neither
// `Send` nor `Sync`: every count stays on the OS thread that opened it, and the undo runs there.
unsafe impl<W: World> Send for Opened<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Opened<W> {}

impl<W: World> Undo for Opened<W> {
    const WHAT: &str = "spdk_bdev_desc";
    type World = W;
    fn world(&self) -> &W {
        self.close.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the thread library is started: the descriptor was opened on a thread of it.
        if unsafe { self.current.always().spdk_get_thread() }.is_null() {
            return Undone::Kept("no spdk_thread is current, and SPDK would end the process");
        }
        // SAFETY: the descriptor is open and its last count is going: no channel of it is left
        // (each holds a count), and by `new`'s contract the thread is the one that opened it.
        unsafe { self.close.always().spdk_bdev_close(self.raw.as_ptr()) };
        Undone::Done
    }
}

/// An open bdev, owned and counted: closed when its last count is dropped.
///
/// | At the last count's drop | What happens |
/// |---|---|
/// | in the process that opened it | `spdk_bdev_close`; the call is told to the world and always made |
/// | there, with no current `spdk_thread` | nothing: SPDK would end the process. The descriptor stays open, the world is told of the leak, and `spdk_subsystem_fini` waits for it without end |
/// | in a forked child | nothing |
///
/// Every [`IoChannel`](crate::IoChannel) of it holds a count, so the descriptor is closed only
/// after its last channel is put. `Clone` adds a count.
///
/// A descriptor belongs to the `spdk_thread` that opened it, and SPDK closes it only there.
/// One of SPDK's threads is no OS thread: it runs on whichever OS thread polls it. The type
/// can hold the OS thread and not the other: it is neither `Send` nor `Sync`, so every count
/// is used and dropped on the OS thread that opened it, and [`new`](Self::new)'s contract asks
/// that the same `spdk_thread` is current there each time.
///
/// ```compile_fail,E0277
/// fn sent<W: worldports::World + Send + Sync + 'static>(desc: devlib_spdk::BdevDesc<W>) {
///     std::thread::spawn(move || drop(desc));
/// }
/// ```
///
/// A descriptor may be dropped inside a callback that a poll of its thread is running. SPDK
/// closes it at once; inside its own event callback, which SPDK holds the descriptor for, it
/// is freed when that callback returns.
pub struct BdevDesc<W: World> {
    counted: Counted<Opened<W>>,
    thread: PhantomData<*const ()>,
}

impl<W: World> BdevDesc<W> {
    /// Opens the bdev `spec` declares, on the calling OS thread's current `spdk_thread`.
    ///
    /// # Errors
    ///
    /// `ENOTSUP` on an OS thread with no current `spdk_thread`, and the open is not made: SPDK
    /// would end the process. Otherwise the library's refusal ([`CreateError`]): `ENODEV` for
    /// a name that is no bdev, `EPERM` for writing to a bdev another module has claimed. The
    /// spec comes back in the error.
    ///
    /// # Safety
    ///
    /// The subsystems were started in this process, in the world of `lib`. Whenever the
    /// descriptor is used, and when it is dropped, the calling OS thread's current
    /// `spdk_thread` is the one current now. `spec.event` is sound to run in a poll of that
    /// thread, does not unwind, and `spec.ctx` is valid until the descriptor is dropped.
    #[track_caller]
    pub unsafe fn new<'a, T>(
        lib: &Bound<W, T>,
        spec: BdevDescSpec<'a>,
    ) -> Result<Self, CreateError<BdevDescSpec<'a>>>
    where
        T: Binds<spdk_bdev_open_ext> + Binds<spdk_bdev_close> + Binds<spdk_get_thread>,
    {
        // SAFETY: the subsystems are started, and with them the thread library.
        if unsafe { lib.spdk_get_thread() }.is_null() {
            return Err(CreateError {
                entry: spdk_bdev_open_ext::ENTRY,
                spec,
                source: io::Error::from_raw_os_error(EOPNOTSUPP.get()),
            });
        }
        let mut raw = core::ptr::null_mut();
        // SAFETY: the name is a C string and `raw` is valid for a write; the callback and its
        // word are sound by this function's contract.
        let rc = unsafe {
            lib.spdk_bdev_open_ext(
                spec.name.as_ptr(),
                spec.write,
                spec.event,
                spec.ctx,
                &raw mut raw,
            )
        };
        let opened = if rc == 0 { NonNull::new(raw) } else { None };
        let Some(raw) = opened else {
            return Err(CreateError {
                entry: spdk_bdev_open_ext::ENTRY,
                spec,
                source: io::Error::from_raw_os_error(rc.saturating_neg()),
            });
        };
        Ok(Self {
            counted: Counted::new(Opened {
                raw,
                close: lib.only::<spdk_bdev_close>(),
                current: lib.only::<spdk_get_thread>(),
            }),
            thread: PhantomData,
        })
    }

    /// The raw descriptor, never null, for submitting. Never pass it to `spdk_bdev_close`:
    /// drop the `BdevDesc` instead.
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::spdk_bdev_desc {
        self.counted.raw.as_ptr()
    }

    /// How many counts are held: this one, its clones, and its channels.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// The process that opened it: the one whose last count closes it, and the one that may
    /// get a channel of it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// Gives the descriptor up without closing it, for a program that closes it itself.
    ///
    /// # Errors
    ///
    /// `EBUSY` while a clone or a channel holds a count, `EPERM` in a forked child: the
    /// descriptor comes back.
    pub fn into_raw(self) -> Result<*mut abi::spdk_bdev_desc, DestroyError<Self>> {
        let raw = self.as_ptr();
        self.counted
            .end(|_| Ok::<(), io::Error>(()))
            .map(|()| raw)
            .map_err(|(counted, why)| {
                ended(
                    spdk_bdev_close::ENTRY,
                    Self {
                        counted,
                        thread: PhantomData,
                    },
                    why,
                )
            })
    }
}

impl<W: World> Clone for BdevDesc<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
            thread: PhantomData,
        }
    }
}

impl<W: World> fmt::Debug for BdevDesc<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BdevDesc")
            .field("raw", &self.counted.raw)
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}
