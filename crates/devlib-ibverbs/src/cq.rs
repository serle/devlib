//! A completion queue, owned and counted: [`Cq`], declared by a [`CqSpec`].
//!
//! Every request posted to a queue pair ends as a completion in a completion queue, which the
//! program takes with `poll_cq`. A queue attached to a [`CompChannel`] can also raise an event
//! on it, asked for one at a time with `req_notify_cq`.

use core::ffi::{c_int, c_void};
use core::fmt;
use core::ptr::{self, NonNull};
use std::io;

use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{Bound, ibv_create_cq, ibv_destroy_cq};
use crate::comp_channel::CompChannel;
use crate::device::Device;
use crate::error::{CreateError, DestroyError, ended, forked, invalid};

/// What a completion queue is created with.
pub struct CqSpec<'a, W: World> {
    /// The device.
    pub device: &'a Device<W>,
    /// The fewest entries the queue must hold; the library may grant more.
    pub cqe: u32,
    /// The channel the queue's events arrive on, if any.
    pub channel: Option<&'a CompChannel<W>>,
    /// Which of the device's completion vectors signals the events, from 0.
    pub comp_vector: u32,
    /// A word of the caller's, handed back by `ibv_get_cq_event`.
    pub cq_context: *mut c_void,
}

impl<W: World> Clone for CqSpec<'_, W> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<W: World> Copy for CqSpec<'_, W> {}

impl<W: World> fmt::Debug for CqSpec<'_, W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CqSpec")
            .field("device", &self.device)
            .field("cqe", &self.cqe)
            .field("channel", &self.channel)
            .field("comp_vector", &self.comp_vector)
            .finish_non_exhaustive()
    }
}

/// The queue a [`Cq`] counts, with the counts it holds of its device and channel.
struct Created<W: World> {
    raw: NonNull<abi::ibv_cq>,
    lib: Bound<W, One<ibv_destroy_cq>>,
    cqe: u32,
    device: Device<W>,
    channel: Option<CompChannel<W>>,
}

// SAFETY: the library's objects may be used from any thread; `Created` is reached only through
// its `Counted`, which shares it read-only and undoes it once.
unsafe impl<W: World> Send for Created<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Created<W> {}

impl<W: World> Undo for Created<W> {
    const WHAT: &str = "ibv_cq";
    type World = W;
    fn world(&self) -> &W {
        self.lib.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the queue is live and its last count is going: no pair names it (each holds
        // a count).
        let code = unsafe { self.lib.always().ibv_destroy_cq(self.raw.as_ptr()) };
        Undone::by_code(code)
    }
}

/// A completion queue, owned and counted: destroyed when its last count is dropped.
///
/// - `Clone` adds a count; a [`Qp`](crate::Qp) that names it holds one, and it holds one of
///   its [`Device`] and of its channel.
/// - Refused before the library is called, each `EINVAL` with the spec back in the error: no
///   entries, more than a C `int` counts, or a channel of another device.
/// - Destroying waits until every event `ibv_get_cq_event` answered for the queue is
///   acknowledged: acknowledge them first, or the drop does not return.
/// - The drop's call is told to the world and always made: a test can refuse
///   [`destroy`](Self::destroy), never a drop. If the drop's call fails, the queue is leaked.
///   In a process that did not create it a drop calls nothing.
pub struct Cq<W: World> {
    counted: Counted<Created<W>>,
}

impl<W: World> Cq<W> {
    /// Creates a queue of at least `spec.cqe` entries on `spec.device`.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a spec refused before the call; otherwise the library's own failure. The
    /// spec comes back in the error.
    #[track_caller]
    pub fn new<'a, T>(
        lib: &Bound<W, T>,
        spec: CqSpec<'a, W>,
    ) -> Result<Self, CreateError<CqSpec<'a, W>>>
    where
        T: Binds<ibv_create_cq> + Binds<ibv_destroy_cq>,
    {
        let entry = ibv_create_cq::ENTRY;
        let context = spec.device.context();
        let foreign = spec
            .channel
            .is_some_and(|channel| channel.device().context() != context);
        let (Ok(cqe), Ok(vector)) = (c_int::try_from(spec.cqe), c_int::try_from(spec.comp_vector))
        else {
            return Err(CreateError {
                entry,
                spec,
                source: invalid(),
            });
        };
        if cqe == 0 || foreign {
            return Err(CreateError {
                entry,
                spec,
                source: invalid(),
            });
        }
        let device = spec.device.creator();
        let parents = [device, spec.channel.map_or(device, CompChannel::creator)];
        let Some(creator) = Creator::over(lib.world(), parents) else {
            return Err(CreateError {
                entry,
                spec,
                source: forked(),
            });
        };
        let channel = spec.channel.map_or(ptr::null_mut(), CompChannel::as_ptr);
        // SAFETY: the device and the channel are live (the spec borrows a count of each), and
        // the channel is the device's.
        let made =
            unsafe { lib.ibv_create_cq(context.as_ptr(), cqe, spec.cq_context, channel, vector) };
        let Some(raw) = NonNull::new(made) else {
            return Err(CreateError {
                entry,
                spec,
                source: io::Error::last_os_error(),
            });
        };
        // SAFETY: the library answered a live queue; the projection stays inside it.
        let granted = unsafe { &raw const (*raw.as_ptr()).cqe };
        // SAFETY: as above; the library wrote the field before it answered.
        let granted = unsafe { granted.read() };
        Ok(Self {
            counted: Counted::with_creator(
                Created {
                    raw,
                    lib: lib.only::<ibv_destroy_cq>(),
                    cqe: granted.cast_unsigned(),
                    device: spec.device.clone(),
                    channel: spec.channel.cloned(),
                },
                creator,
            ),
        })
    }

    /// Destroys the queue now, waiting until every event it was given is acknowledged.
    ///
    /// # Errors
    ///
    /// `EBUSY` while another count is held (a clone, or a pair that names it), and no call is
    /// made; `EPERM` in a process that did not create it; or the library's failure. The queue
    /// comes back in the error, for destroying again.
    #[track_caller]
    pub fn destroy(self) -> Result<(), DestroyError<Self>> {
        let entry = ibv_destroy_cq::ENTRY;
        self.counted
            .end(|queue| {
                // SAFETY: the queue is live and this is its last count; on success it is not
                // used again.
                let code = unsafe { queue.lib.ibv_destroy_cq(queue.raw.as_ptr()) };
                if code == 0 {
                    Ok(())
                } else {
                    Err(io::Error::from_raw_os_error(code))
                }
            })
            .map_err(|(counted, why)| ended(entry, Self { counted }, why))
    }

    /// The raw `ibv_cq`, never null, for the calls not wrapped here (`poll_cq`,
    /// `req_notify_cq`, `ibv_ack_cq_events`). Never pass it to `ibv_destroy_cq`: drop the
    /// queue instead.
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::ibv_cq {
        self.counted.raw.as_ptr()
    }

    /// The device it was created on.
    #[must_use]
    pub fn device(&self) -> &Device<W> {
        &self.counted.device
    }

    /// The channel its events arrive on, if any.
    #[must_use]
    pub fn channel(&self) -> Option<&CompChannel<W>> {
        self.counted.channel.as_ref()
    }

    /// The open device's context.
    #[must_use]
    pub fn context(&self) -> NonNull<abi::ibv_context> {
        self.counted.device.context()
    }

    /// How many entries the library granted at creation: at least what was asked for.
    #[must_use]
    pub fn cqe(&self) -> u32 {
        self.counted.cqe
    }

    /// How many counts of the queue are held, this one included.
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

impl<W: World> Clone for Cq<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Cq<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cq")
            .field("raw", &self.counted.raw)
            .field("cqe", &self.counted.cqe)
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}
