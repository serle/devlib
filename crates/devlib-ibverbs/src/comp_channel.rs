//! A completion channel, owned and counted: [`CompChannel`].
//!
//! A channel is a file the kernel makes readable when a completion queue attached to it has
//! an event, so a thread can sleep until there is work instead of polling.

use core::fmt;
use core::ptr::NonNull;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, RawFd};

use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{Bound, ibv_create_comp_channel, ibv_destroy_comp_channel};
use crate::device::Device;
use crate::error::{CreateError, DestroyError, ended, forked};

/// The channel a [`CompChannel`] counts, with the count it holds of its device.
struct Created<W: World> {
    raw: NonNull<abi::ibv_comp_channel>,
    fd: RawFd,
    lib: Bound<W, One<ibv_destroy_comp_channel>>,
    device: Device<W>,
}

// SAFETY: the library's objects may be used from any thread; `Created` is reached only through
// its `Counted`, which shares it read-only and undoes it once.
unsafe impl<W: World> Send for Created<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Created<W> {}

impl<W: World> Undo for Created<W> {
    const WHAT: &str = "ibv_comp_channel";
    type World = W;
    fn world(&self) -> &W {
        self.lib.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the channel is live and its last count is going: no queue is attached (each
        // holds a count).
        let code = unsafe {
            self.lib
                .always()
                .ibv_destroy_comp_channel(self.raw.as_ptr())
        };
        Undone::by_code(code)
    }
}

/// A completion channel, owned and counted: destroyed when its last count is dropped.
///
/// - `Clone` adds a count; a [`Cq`](crate::Cq) attached to it holds one, and it holds one of
///   its [`Device`].
/// - Its file is lent ([`AsFd`]): readable when an event waits for `ibv_get_cq_event`.
/// - The drop's call is told to the world and always made; if it fails, the channel is leaked.
///   In a process that did not create it a drop calls nothing, and
///   [`destroy`](Self::destroy) answers `EPERM`.
pub struct CompChannel<W: World> {
    counted: Counted<Created<W>>,
}

impl<W: World> CompChannel<W> {
    /// Creates a channel on `device`, holding a count of it.
    ///
    /// # Errors
    ///
    /// The library's failure, with the device.
    #[track_caller]
    pub fn new<'d, T>(
        lib: &Bound<W, T>,
        device: &'d Device<W>,
    ) -> Result<Self, CreateError<&'d Device<W>>>
    where
        T: Binds<ibv_create_comp_channel> + Binds<ibv_destroy_comp_channel>,
    {
        let Some(creator) = Creator::over(lib.world(), [device.creator()]) else {
            return Err(CreateError {
                entry: ibv_create_comp_channel::ENTRY,
                spec: device,
                source: forked(),
            });
        };
        // SAFETY: the device is open: `device` holds a count of it.
        let made = unsafe { lib.ibv_create_comp_channel(device.context().as_ptr()) };
        let Some(raw) = NonNull::new(made) else {
            return Err(CreateError {
                entry: ibv_create_comp_channel::ENTRY,
                spec: device,
                source: io::Error::last_os_error(),
            });
        };
        // SAFETY: the library answered a live channel; the projection stays inside it.
        let fd = unsafe { &raw const (*raw.as_ptr()).fd };
        // SAFETY: as above; the field is written once, before the call returned.
        let fd = unsafe { fd.read() };
        Ok(Self {
            counted: Counted::with_creator(
                Created {
                    raw,
                    fd,
                    lib: lib.only::<ibv_destroy_comp_channel>(),
                    device: device.clone(),
                },
                creator,
            ),
        })
    }

    /// Destroys the channel now.
    ///
    /// # Errors
    ///
    /// `EBUSY` while another count is held (a clone, or an attached queue), and no call is
    /// made; `EPERM` in a process that did not create it; or the library's failure. The channel
    /// comes back in the error, whole: the library checks before it closes anything.
    #[track_caller]
    pub fn destroy(self) -> Result<(), DestroyError<Self>> {
        let entry = ibv_destroy_comp_channel::ENTRY;
        self.counted
            .end(|channel| {
                // SAFETY: the channel is live and this is its last count; on success it is not
                // used again.
                let code = unsafe { channel.lib.ibv_destroy_comp_channel(channel.raw.as_ptr()) };
                if code == 0 {
                    Ok(())
                } else {
                    Err(io::Error::from_raw_os_error(code))
                }
            })
            .map_err(|(counted, why)| ended(entry, Self { counted }, why))
    }

    /// The raw `ibv_comp_channel`, never null, for the calls not wrapped here
    /// (`ibv_get_cq_event`). Never pass it to `ibv_destroy_comp_channel`: drop the channel
    /// instead.
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::ibv_comp_channel {
        self.counted.raw.as_ptr()
    }

    /// The device it was created on.
    #[must_use]
    pub fn device(&self) -> &Device<W> {
        &self.counted.device
    }

    /// How many counts of the channel are held, this one included.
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
}

impl<W: World> Clone for CompChannel<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> AsFd for CompChannel<W> {
    /// The channel's file: readable when an event waits. Setting it non-blocking is the
    /// caller's to do.
    fn as_fd(&self) -> BorrowedFd<'_> {
        // SAFETY: the library opened the file with the channel and closes it with it, which
        // the borrow of `self` (a count) outlasts.
        unsafe { BorrowedFd::borrow_raw(self.counted.fd) }
    }
}

impl<W: World> fmt::Debug for CompChannel<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompChannel")
            .field("raw", &self.counted.raw)
            .field("counts", &self.counted.counts())
            .finish_non_exhaustive()
    }
}
