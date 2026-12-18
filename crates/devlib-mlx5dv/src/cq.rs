//! A completion queue, polled directly: [`Cq`].

use core::fmt;

use devlib::One;
use devlib_ibverbs as verbs;
use devlib_ibverbs::CompChannel;
use devlib_ibverbs::abi::ibv_cq;
use worldports::{Site, World};

use crate::catalogue::{Bound, arm, mlx5dv_init_obj};
use crate::cq_ring::{Arm, CqRing};
use crate::cqe::Cqe;

/// The completion queue of an attached pair's sends, read by the program itself: no library
/// call is made to poll it.
///
/// It holds a count of verbs' queue. It is the one reader, so it can move to another thread and
/// is not shared.
pub struct Cq<W: World> {
    ring: CqRing,
    /// The queue as its calls are made on it.
    raw: *mut ibv_cq,
    /// The world the calls are made in.
    lib: Bound<W, One<mlx5dv_init_obj>>,
    /// Given up last: the ring is its memory.
    cq: verbs::Cq<W>,
}

// SAFETY: the ring's pointers are to the queue's own memory and registers, which any thread may
// use, and this is their only user; they live as long as the count it holds.
unsafe impl<W: World> Send for Cq<W> {}

impl<W: World> Cq<W> {
    pub(crate) fn new(lib: Bound<W, One<mlx5dv_init_obj>>, cq: verbs::Cq<W>, ring: CqRing) -> Self {
        Self {
            ring,
            raw: cq.as_ptr(),
            lib,
            cq,
        }
    }

    /// The next completion, if the card has written one. It never waits, and calls nothing: a
    /// thread that spins on it is told to the world by an idle hint.
    ///
    /// Give it to [`Sq::retire`](crate::Sq::retire), then drop it.
    #[inline]
    pub fn poll(&mut self) -> Option<Cqe<'_>> {
        self.ring.poll(self.lib.world())
    }

    /// Asks for one event on the queue's channel, told to the world as `mlx5dv.arm`.
    ///
    /// Poll once more after it and before waiting: a completion that was there already raises no
    /// event. After an event, call [`event_taken`](Self::event_taken) before arming again.
    #[inline]
    #[track_caller]
    pub fn arm(&mut self, which: Arm) {
        // SAFETY: the ring is the queue's own.
        unsafe { self.lib.arm(self.raw, &mut self.ring, which) };
    }

    /// The queue seen through `site`, for one labelled arm.
    #[inline(always)]
    pub fn at(&mut self, site: Site<arm>) -> AtCq<'_, W> {
        AtCq { cq: self, site }
    }

    /// Says that `ibv_get_cq_event` answered an event of this queue's: the card takes the next
    /// arm only once it counts that event.
    #[inline]
    pub fn event_taken(&mut self) {
        self.ring.count_event();
    }

    /// The channel its events arrive on, if any.
    #[must_use]
    pub fn channel(&self) -> Option<&CompChannel<W>> {
        self.cq.channel()
    }

    /// The raw `ibv_cq`, for `ibv_ack_cq_events` and for telling whose event one is. Never
    /// polled, armed or destroyed through it.
    #[must_use]
    pub fn as_ptr(&self) -> *mut ibv_cq {
        self.raw
    }
}

impl<W: World> fmt::Debug for Cq<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cq")
            .field("cq", &self.cq)
            .finish_non_exhaustive()
    }
}

/// A completion queue seen through one site: it makes one arm.
pub struct AtCq<'q, W: World> {
    cq: &'q mut Cq<W>,
    site: Site<arm>,
}

impl<W: World> AtCq<'_, W> {
    /// [`Cq::arm`], labelled.
    #[inline]
    #[track_caller]
    pub fn arm(self, which: Arm) {
        let Self { cq, site } = self;
        // SAFETY: the ring is the queue's own.
        unsafe { cq.lib.at(site).arm(cq.raw, &mut cq.ring, which) };
    }
}

impl<W: World> fmt::Debug for AtCq<'_, W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AtCq").field("site", &self.site).finish()
    }
}
