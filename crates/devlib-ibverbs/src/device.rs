//! An open device and a protection domain on it, owned and counted: [`Device`] and [`Pd`].
//!
//! Everything else is made on these two: completion channels and queues on the device,
//! registrations, queue pairs and shared receive queues in a domain. Each of those holds a count
//! of its parent, so a parent is closed only once its last child is gone, in whatever order the
//! program drops them.

use core::ffi::CStr;
use core::fmt;
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicBool, Ordering};
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd};

use devlib::errno::{EAGAIN, EINTR};
use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, LibraryFd, Os, StatusFlag, World};

use crate::abi;
use crate::async_event::AsyncEvent;
use crate::catalogue::{
    Bound, ibv_ack_async_event, ibv_alloc_pd, ibv_close_device, ibv_dealloc_pd,
    ibv_free_device_list, ibv_get_async_event, ibv_get_device_list, ibv_get_device_name,
    ibv_open_device,
};
use crate::error::{CreateError, DestroyError, ended, forked};

/// The open context a [`Device`] counts.
struct Opened<W: World> {
    raw: NonNull<abi::ibv_context>,
    /// The context's `async_fd` was made non-blocking.
    nonblocking: AtomicBool,
    lib: Bound<W, One<ibv_close_device>>,
}

// SAFETY: the library's objects may be used from any thread; `Opened` is reached only through
// its `Counted`, which shares it read-only and undoes it once.
unsafe impl<W: World> Send for Opened<W> {}
// SAFETY: as above: `&Opened` reads its own fields.
unsafe impl<W: World> Sync for Opened<W> {}

impl<W: World> Undo for Opened<W> {
    const WHAT: &str = "ibv_context";
    type World = W;
    fn world(&self) -> &W {
        self.lib.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the context is live, its last count is going, and nothing made on it is
        // left (each holds a count).
        let code = unsafe { self.lib.always().ibv_close_device(self.raw.as_ptr()) };
        Undone::by_code(code)
    }
}

/// An open device, owned and counted: closed when its last count is dropped.
///
/// - `Clone` adds a count; every channel and completion queue made on it, and every
///   [`Pd`], holds one. So it is never closed while anything made on it lives.
/// - The drop's call is told to the world and always made. In a process that did not open it
///   (a forked child, which shares the parent's command descriptor) a drop calls nothing, and
///   [`close`](Self::close) answers `EPERM`.
pub struct Device<W: World> {
    counted: Counted<Opened<W>>,
}

impl<W: World> Device<W> {
    /// Opens the device the host lists as `name` (`mlx5_0`).
    ///
    /// # Errors
    ///
    /// `ENODEV` where the host lists no such device, the list's failure, or the open's. The
    /// name comes back in the error.
    #[track_caller]
    pub fn open<'n, T>(lib: &Bound<W, T>, name: &'n str) -> Result<Self, CreateError<&'n str>>
    where
        T: Binds<ibv_get_device_list>
            + Binds<ibv_free_device_list>
            + Binds<ibv_get_device_name>
            + Binds<ibv_open_device>
            + Binds<ibv_close_device>,
    {
        let failed = |entry, source| CreateError {
            entry,
            spec: name,
            source,
        };
        // SAFETY: no count is asked for; the list is freed once, below.
        let list = unsafe { lib.ibv_get_device_list(ptr::null_mut()) };
        if list.is_null() {
            return Err(failed(
                ibv_get_device_list::ENTRY,
                io::Error::last_os_error(),
            ));
        }
        let mut opened = Err(io::Error::from_raw_os_error(devlib::errno::ENODEV.get()));
        for i in 0.. {
            // SAFETY: the list is null-terminated, and `i` is at most the null's index.
            let element = unsafe { list.add(i) };
            // SAFETY: every element up to the null is readable.
            let device = unsafe { element.read() };
            if device.is_null() {
                break;
            }
            // SAFETY: the device is of the list, which is not yet freed.
            let listed = unsafe { lib.ibv_get_device_name(device) };
            // SAFETY: the library answers a C string the device owns, or null.
            let listed = (!listed.is_null()).then(|| unsafe { CStr::from_ptr(listed) });
            if listed.is_some_and(|listed| listed.to_bytes() == name.as_bytes()) {
                // SAFETY: the device is of the list, not yet freed; the context outlives it.
                let context = unsafe { lib.ibv_open_device(device) };
                opened = NonNull::new(context).ok_or_else(io::Error::last_os_error);
                break;
            }
        }
        // SAFETY: the list came from the call above; no device of it is used after this.
        unsafe { lib.always().ibv_free_device_list(list) };
        let raw = opened.map_err(|source| failed(ibv_open_device::ENTRY, source))?;
        Ok(Self {
            counted: Counted::new(Opened {
                raw,
                nonblocking: AtomicBool::new(false),
                lib: lib.only::<ibv_close_device>(),
            }),
        })
    }

    /// Closes the device now.
    ///
    /// # Errors
    ///
    /// `EBUSY` while another count is held (a clone, or anything made on the device), and no
    /// call is made; `EPERM` in a process that did not open it; or the library's failure. The
    /// device comes back in the error.
    #[track_caller]
    pub fn close(self) -> Result<(), DestroyError<Self>> {
        let entry = ibv_close_device::ENTRY;
        self.counted
            .end(|opened| {
                // SAFETY: the context is live and this is its last count; on success it is not
                // used again.
                let code = unsafe { opened.lib.ibv_close_device(opened.raw.as_ptr()) };
                if code == 0 {
                    Ok(())
                } else {
                    Err(io::Error::last_os_error())
                }
            })
            .map_err(|(counted, why)| ended(entry, Self { counted }, why))
    }

    /// The open device's context, for the calls not wrapped here. Never pass it to
    /// `ibv_close_device`: drop the `Device` instead.
    #[must_use]
    pub fn context(&self) -> NonNull<abi::ibv_context> {
        self.counted.raw
    }

    /// The device's file of asynchronous events, readable while one waits: one a device, whatever
    /// is made on it. To poll it or ring it in a world, name it there as a
    /// [`LibraryFd`]. Never read it: take events with
    /// [`next_async_event`](Self::next_async_event).
    #[must_use]
    pub fn async_fd(&self) -> BorrowedFd<'_> {
        // SAFETY: the context is live; the projection stays inside it.
        let fd = unsafe { &raw const (*self.counted.raw.as_ptr()).async_fd };
        // SAFETY: as above; the library writes the field only as it opens the device.
        let fd = unsafe { fd.read() };
        // SAFETY: the library opened the file with the context and closes it with it, which the
        // borrow of `self` (a count) outlasts.
        unsafe { BorrowedFd::borrow_raw(fd) }
    }

    /// Takes the next asynchronous event and acknowledges it (`ibv_get_async_event`, then
    /// `ibv_ack_async_event`); `None` where none waits. It never waits: the first call makes
    /// the device's file non-blocking, for every reader of it.
    ///
    /// Each event is answered once, to whichever caller takes it. Destroying a queue or a pair
    /// waits for the acknowledgement of every event of it that was taken, so none is left owing
    /// one. A cold path: one or two calls into the kernel.
    ///
    /// # Errors
    ///
    /// The file's failure: `EIO` once the device is gone from the host and no event is left.
    /// `EPERM` in a process that did not open the device (a forked child shares the parent's
    /// file, and would take its events), and no call is made.
    #[track_caller]
    pub fn next_async_event<T>(&self, lib: &Bound<W, T>) -> io::Result<Option<AsyncEvent>>
    where
        T: Binds<ibv_get_async_event> + Binds<ibv_ack_async_event>,
    {
        if !self.creator().is_current(lib.world()) {
            return Err(forked());
        }
        if !self.counted.nonblocking.load(Ordering::Relaxed) {
            let fd = self.async_fd();
            // SAFETY: the file stays open while `self` is borrowed.
            let fd = unsafe { LibraryFd::borrow_raw(fd.as_raw_fd()) };
            lib.world()
                .os()
                .fcntl_setfl(&fd, StatusFlag::NonBlock, true)?;
            self.counted.nonblocking.store(true, Ordering::Relaxed);
        }
        let mut event = abi::ibv_async_event::default();
        // SAFETY: the context is open, and `event` is valid for the write.
        let code = unsafe { lib.ibv_get_async_event(self.context().as_ptr(), &raw mut event) };
        if code != 0 {
            let why = io::Error::last_os_error();
            let none = [EAGAIN.get(), EINTR.get()].map(Some);
            return if none.contains(&why.raw_os_error()) {
                Ok(None)
            } else {
                Err(why)
            };
        }
        // SAFETY: the library stored the event.
        let read = unsafe { AsyncEvent::read(&event) };
        // SAFETY: the event was answered just now and is acknowledged once, here; what it names
        // lives, since its destroy waits for this.
        unsafe { lib.always().ibv_ack_async_event(&raw mut event) };
        Ok(Some(read))
    }

    /// How many counts of the device are held, this one included.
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

impl<W: World> Clone for Device<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Device<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Device")
            .field("context", &self.counted.raw)
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}

/// The allocated domain a [`Pd`] counts, with the count it holds of its device.
struct Allocated<W: World> {
    raw: NonNull<abi::ibv_pd>,
    lib: Bound<W, One<ibv_dealloc_pd>>,
    device: Device<W>,
}

// SAFETY: as `Opened`'s.
unsafe impl<W: World> Send for Allocated<W> {}
// SAFETY: as `Opened`'s.
unsafe impl<W: World> Sync for Allocated<W> {}

impl<W: World> Undo for Allocated<W> {
    const WHAT: &str = "ibv_pd";
    type World = W;
    fn world(&self) -> &W {
        self.lib.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the domain is live and its last count is going: nothing made in it is left.
        let code = unsafe { self.lib.always().ibv_dealloc_pd(self.raw.as_ptr()) };
        Undone::by_code(code)
    }
}

/// A protection domain, owned and counted: freed when its last count is dropped.
///
/// - `Clone` adds a count; every registration, queue pair and shared receive queue made in it
///   holds one, and it holds one of its [`Device`].
/// - The drop's call is told to the world and always made; if it fails, the domain is leaked.
///   In a process that did not allocate it a drop calls nothing, and
///   [`destroy`](Self::destroy) answers `EPERM`.
pub struct Pd<W: World> {
    counted: Counted<Allocated<W>>,
}

impl<W: World> Pd<W> {
    /// Allocates a protection domain on `device`, holding a count of it.
    ///
    /// # Errors
    ///
    /// The library's failure; the device comes back in the error.
    #[track_caller]
    pub fn new<'d, T>(
        lib: &Bound<W, T>,
        device: &'d Device<W>,
    ) -> Result<Self, CreateError<&'d Device<W>>>
    where
        T: Binds<ibv_alloc_pd> + Binds<ibv_dealloc_pd>,
    {
        let Some(creator) = Creator::over(lib.world(), [device.creator()]) else {
            return Err(CreateError {
                entry: ibv_alloc_pd::ENTRY,
                spec: device,
                source: forked(),
            });
        };
        // SAFETY: the device is open: `device` holds a count of it.
        let made = unsafe { lib.ibv_alloc_pd(device.context().as_ptr()) };
        let Some(raw) = NonNull::new(made) else {
            return Err(CreateError {
                entry: ibv_alloc_pd::ENTRY,
                spec: device,
                source: io::Error::last_os_error(),
            });
        };
        Ok(Self {
            counted: Counted::with_creator(
                Allocated {
                    raw,
                    lib: lib.only::<ibv_dealloc_pd>(),
                    device: device.clone(),
                },
                creator,
            ),
        })
    }

    /// Opens the device the host lists as `name` and allocates a domain on it: the domain
    /// holds the device's only count.
    ///
    /// # Errors
    ///
    /// As [`Device::open`], or the allocation's failure; the name comes back in the error.
    #[track_caller]
    pub fn open<'n, T>(lib: &Bound<W, T>, name: &'n str) -> Result<Self, CreateError<&'n str>>
    where
        T: Binds<ibv_get_device_list>
            + Binds<ibv_free_device_list>
            + Binds<ibv_get_device_name>
            + Binds<ibv_open_device>
            + Binds<ibv_close_device>
            + Binds<ibv_alloc_pd>
            + Binds<ibv_dealloc_pd>,
    {
        let device = Device::open(lib, name)?;
        Self::new(lib, &device).map_err(|e| {
            let (_, source) = e.into_parts();
            CreateError {
                entry: ibv_alloc_pd::ENTRY,
                spec: name,
                source,
            }
        })
    }

    /// Frees the domain now.
    ///
    /// # Errors
    ///
    /// `EBUSY` while another count is held (a clone, or anything made in it), and no call is
    /// made; `EPERM` in a process that did not allocate it; or the library's failure. The
    /// domain comes back in the error, whole.
    #[track_caller]
    pub fn destroy(self) -> Result<(), DestroyError<Self>> {
        let entry = ibv_dealloc_pd::ENTRY;
        self.counted
            .end(|domain| {
                // SAFETY: the domain is live and this is its last count; on success it is not
                // used again.
                let code = unsafe { domain.lib.ibv_dealloc_pd(domain.raw.as_ptr()) };
                if code == 0 {
                    Ok(())
                } else {
                    Err(io::Error::from_raw_os_error(code))
                }
            })
            .map_err(|(counted, why)| ended(entry, Self { counted }, why))
    }

    /// The domain, for the calls not wrapped here. Never pass it to `ibv_dealloc_pd`: drop
    /// the `Pd` instead.
    #[must_use]
    pub fn as_non_null(&self) -> NonNull<abi::ibv_pd> {
        self.counted.raw
    }

    /// The device the domain is on.
    #[must_use]
    pub fn device(&self) -> &Device<W> {
        &self.counted.device
    }

    /// How many counts of the domain are held, this one included.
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

impl<W: World> Clone for Pd<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Pd<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pd")
            .field("raw", &self.counted.raw)
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}
