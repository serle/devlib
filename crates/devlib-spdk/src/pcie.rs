//! SPDK's own use of the VFIO container, kept off a range another library uses:
//! [`PcieHold`], the env layer's count of its controllers on the PCI bus and of its registered
//! ranges, and [`Detach`], a controller's detach that may have to wait.
//!
//! SPDK keeps a list of the ranges registered with it, and acts on it outside any unregister:
//!
//! | SPDK's PCI devices | What SPDK does to every registered range |
//! |---|---|
//! | the first arrives | maps it, stopping at the first range the container has mapped already |
//! | the last leaves | unmaps it, whoever else uses the map |
//! | none, at a registration | leaves it unmapped until the first arrives |
//!
//! So over the program's own EAL neither edge may come while a registered range has another reach
//! (a `DmaMap` of devlib-dpdk's):
//!
//! - the first controller's attach is refused while a range is shared;
//! - the last controller's detach waits for the shared ranges' registrations to end;
//! - from before either edge until it is over, every registered range is closed to other
//!   reaches, so none is shared under it.
//!
//! The count is of the controllers this crate attached. One attached through the raw rows is
//! not in it: SPDK's own count is then higher, so an edge the rules see may be none, and they are
//! only stricter; but nothing refuses the raw attach itself under a shared range.

use core::ptr::NonNull;

use devlib::{One, Undone};
use worldports::{Os, World};

use crate::abi;
use crate::catalogue::{Bound, spdk_nvme_detach};

/// What a controller that could not be detached is reported by.
pub(crate) const CONTROLLER: &str = "spdk_nvme_ctrlr";

/// The detach of a controller no one holds any more.
pub(crate) struct Detach<W: World> {
    pub(crate) raw: NonNull<abi::spdk_nvme_ctrlr>,
    pub(crate) detach: Bound<W, One<spdk_nvme_detach>>,
}

// SAFETY: an attached controller belongs to no thread: the driver locks it for what threads do
// to it, and the one use left of this one is its detach.
unsafe impl<W: World> Send for Detach<W> {}

impl<W: World> Detach<W> {
    /// Detaches the controller, waiting for its shutdown. A failure leaves it attached, with no
    /// one to hand it to.
    pub(crate) fn run(&self) -> Undone {
        // SAFETY: the controller is attached and its last count is gone: every pair of it has
        // ended (each held a count), or was forgotten: the detach frees a forgotten one, and
        // its callbacks write into slots its storage keeps for good.
        let code = unsafe { self.detach.always().spdk_nvme_detach(self.raw.as_ptr()) };
        Undone::by_code(code)
    }

    /// As [`run`](Self::run), for a detach that had to wait: its owner is gone, so a failure is
    /// told to the world here.
    pub(crate) fn run_waited(self) {
        let os = self.detach.world().os();
        match self.run() {
            Undone::Done => {}
            Undone::Refused(code) => {
                os.report_leak(CONTROLLER, format_args!("its undo failed: {code}"));
            }
            Undone::Kept(why) => os.report_leak(CONTROLLER, format_args!("{why}")),
        }
    }
}

/// The env layer's controllers on the PCI bus and its registered ranges. `D` is a controller's
/// detach, held back where it would be the last one's under a shared range.
///
/// `close` closes the ranges given to other reaches, or fails and changes nothing where one is
/// shared; `open` opens them again. A detach that comes back is the caller's to run, outside the
/// lock this is under (it waits for the controller's shutdown), and then [`left`](Self::left).
pub(crate) struct PcieHold<D> {
    attached: usize,
    /// Attaches under way: SPDK may have the device already, or not yet.
    arriving: usize,
    /// Detaches under way: SPDK may have the device still.
    leaving: usize,
    /// The ranges are closed to other reaches.
    closed: bool,
    /// The registered ranges' first bytes: one a registration.
    ranges: Vec<usize>,
    /// At most one: it is parked when `attached` falls to 0, and taken when it next rises.
    parked: Option<D>,
}

impl<D> Default for PcieHold<D> {
    fn default() -> Self {
        Self {
            attached: 0,
            arriving: 0,
            leaving: 0,
            closed: false,
            ranges: Vec::new(),
            parked: None,
        }
    }
}

impl<D> PcieHold<D> {
    /// Whether SPDK has a controller that is not on its way out: one whose detach is parked
    /// included.
    fn settled(&self) -> bool {
        self.attached > 0 || self.parked.is_some()
    }

    fn close<E>(&mut self, close: impl FnOnce(&[usize]) -> Result<(), E>) -> Result<(), E> {
        if !self.closed {
            close(&self.ranges)?;
            self.closed = true;
        }
        Ok(())
    }

    /// Opens the ranges unless an edge may still come: no settled controller, and one under way.
    fn open(&mut self, open: impl FnOnce(&[usize])) {
        let edge = !self.settled() && (self.arriving > 0 || self.leaving > 0);
        if self.closed && !edge {
            self.closed = false;
            open(&self.ranges);
        }
    }

    /// A controller is about to be attached. Where it may be SPDK's first, the ranges are closed,
    /// or it is refused, and nothing changed.
    pub(crate) fn arrives<E>(
        &mut self,
        close: impl FnOnce(&[usize]) -> Result<(), E>,
    ) -> Result<(), E> {
        if !self.settled() {
            self.close(close)?;
        }
        self.arriving += 1;
        Ok(())
    }

    /// The attach is over. Of one that succeeded a parked detach comes back: it is no longer the
    /// last one's.
    #[must_use]
    pub(crate) fn arrived(&mut self, attached: bool, open: impl FnOnce(&[usize])) -> Option<D> {
        self.arriving -= 1;
        let waited = if attached { self.stays() } else { None };
        self.open(open);
        waited
    }

    /// Counts a controller that SPDK has, and takes the parked detach, now under way.
    fn stays(&mut self) -> Option<D> {
        self.attached += 1;
        let waited = self.parked.take();
        self.leaving += usize::from(waited.is_some());
        waited
    }

    /// A controller is about to be detached: refused, and nothing changed, where it is the last
    /// and a range is shared.
    pub(crate) fn leaves<E>(
        &mut self,
        close: impl FnOnce(&[usize]) -> Result<(), E>,
    ) -> Result<(), E> {
        if self.attached == 1 {
            self.close(close)?;
        }
        self.attached = self.attached.saturating_sub(1);
        self.leaving += 1;
        Ok(())
    }

    /// The detach is over.
    pub(crate) fn left(&mut self, open: impl FnOnce(&[usize])) {
        self.leaving -= 1;
        self.open(open);
    }

    /// The detach failed, and its owner still has the controller: counted again, as by
    /// [`arrived`](Self::arrived).
    #[must_use]
    pub(crate) fn stayed(&mut self, open: impl FnOnce(&[usize])) -> Option<D> {
        self.leaving -= 1;
        let waited = self.stays();
        self.open(open);
        waited
    }

    /// As [`leaves`](Self::leaves), for a controller no one holds: its detach comes back to be
    /// run now, or is parked.
    #[must_use]
    pub(crate) fn dropped<E>(
        &mut self,
        detach: D,
        close: impl FnOnce(&[usize]) -> Result<(), E>,
    ) -> Option<D> {
        if self.leaves(close).is_ok() {
            return Some(detach);
        }
        self.attached = 0;
        self.parked = Some(detach);
        None
    }

    /// A range is being registered. Answers whether the ranges are closed: the caller then closes
    /// this one too.
    pub(crate) fn registered(&mut self, at: usize) -> bool {
        self.ranges.push(at);
        self.closed
    }

    /// A registration of the range at `at` is over: a parked detach comes back once no range
    /// left is shared.
    #[must_use]
    pub(crate) fn ended<E>(
        &mut self,
        at: usize,
        close: impl FnOnce(&[usize]) -> Result<(), E>,
    ) -> Option<D> {
        if let Some(index) = self.ranges.iter().position(|&range| range == at) {
            self.ranges.swap_remove(index);
        }
        if self.parked.is_none() || self.close(close).is_err() {
            return None;
        }
        self.leaving += 1;
        self.parked.take()
    }

    /// The parked detach, for the env layer's end.
    #[must_use]
    pub(crate) fn unpark(&mut self) -> Option<D> {
        self.parked.take()
    }
}

#[cfg(test)]
mod tests {
    use core::cell::RefCell;

    use super::PcieHold;

    const R1: usize = 0x20_0000;
    const R2: usize = 0x40_0000;
    const R3: usize = 0x60_0000;

    /// The EAL's records as the hold sees them: which ranges are shared, and which are closed.
    #[derive(Default)]
    struct Maps {
        shared: RefCell<Vec<usize>>,
        closed: RefCell<Vec<usize>>,
    }

    impl Maps {
        fn share(&self, at: usize) {
            self.shared.borrow_mut().push(at);
        }

        fn end(&self, at: usize) {
            self.shared.borrow_mut().retain(|&range| range != at);
        }

        fn close(&self) -> impl FnOnce(&[usize]) -> Result<(), usize> {
            |ranges| {
                if let Some(&at) = ranges.iter().find(|at| self.shared.borrow().contains(at)) {
                    return Err(at);
                }
                *self.closed.borrow_mut() = ranges.to_vec();
                Ok(())
            }
        }

        fn open(&self) -> impl FnOnce(&[usize]) {
            |_| self.closed.borrow_mut().clear()
        }

        fn is_open(&self) -> bool {
            self.closed.borrow().is_empty()
        }
    }

    /// A hold with one controller attached.
    fn one(maps: &Maps) -> PcieHold<&'static str> {
        let mut hold = PcieHold::default();
        hold.arrives(maps.close()).expect("nothing is shared");
        assert_eq!(hold.arrived(true, maps.open()), None);
        hold
    }

    #[test]
    fn the_first_attach_is_refused_under_a_shared_range_and_taken_once_it_ends() {
        let (maps, mut hold) = (Maps::default(), PcieHold::<()>::default());
        assert!(!hold.registered(R1));
        assert!(!hold.registered(R2));
        maps.share(R2);
        assert_eq!(hold.arrives(maps.close()), Err(R2), "the range is named");
        assert!(maps.is_open(), "nothing changed");
        maps.end(R2);
        hold.arrives(maps.close()).expect("no range is shared");
        assert_eq!(*maps.closed.borrow(), [R1, R2], "closed under the attach");
        assert!(hold.registered(R3), "a range that comes now too");
        assert_eq!(hold.arrived(true, maps.open()), None);
        assert!(maps.is_open(), "SPDK has them mapped");
        // With one attached a second is never refused.
        maps.share(R1);
        hold.arrives(maps.close()).expect("not the first");
        assert_eq!(hold.arrived(true, maps.open()), None);
    }

    #[test]
    fn a_failed_first_attach_opens_the_ranges_again() {
        let (maps, mut hold) = (Maps::default(), PcieHold::<()>::default());
        hold.registered(R1);
        // Two at once: the ranges stay closed until neither may be the first.
        hold.arrives(maps.close()).expect("nothing is shared");
        hold.arrives(maps.close()).expect("closed already");
        assert_eq!(hold.arrived(false, maps.open()), None);
        assert!(!maps.is_open());
        assert_eq!(hold.arrived(false, maps.open()), None);
        assert!(maps.is_open());
        maps.share(R1);
        assert_eq!(hold.arrives(maps.close()), Err(R1));
    }

    #[test]
    fn the_last_detach_waits_for_every_shared_range_to_end() {
        let maps = Maps::default();
        let mut hold = one(&maps);
        hold.arrives(maps.close()).expect("not the first");
        assert_eq!(hold.arrived(true, maps.open()), None);
        hold.registered(R1);
        hold.registered(R2);
        maps.share(R1);
        maps.share(R2);
        // Not the last: nothing is asked.
        assert_eq!(hold.dropped("first", maps.close()), Some("first"));
        hold.left(maps.open());
        // The last, under a shared range: refused to its owner, parked for a drop.
        assert_eq!(hold.leaves(maps.close()), Err(R1));
        assert_eq!(hold.dropped("last", maps.close()), None);
        // SPDK still has the device, so an attach now is not the first.
        hold.arrives(maps.close()).expect("not the first");
        assert_eq!(hold.arrived(false, maps.open()), None);
        // One range ends and the other is still shared; then that ends too.
        maps.end(R1);
        assert_eq!(hold.ended(R1, maps.close()), None);
        hold.registered(R3);
        maps.end(R2);
        assert_eq!(hold.ended(R2, maps.close()), Some("last"));
        assert_eq!(*maps.closed.borrow(), [R3], "until it has run");
        hold.left(maps.open());
        assert!(maps.is_open(), "SPDK has no device and no map");
        assert_eq!(hold.unpark(), None, "it came back once");
    }

    #[test]
    fn a_new_controller_takes_the_last_place_of_a_parked_one() {
        let maps = Maps::default();
        let mut hold = one(&maps);
        hold.registered(R1);
        maps.share(R1);
        assert_eq!(hold.dropped("old", maps.close()), None);
        hold.arrives(maps.close()).expect("not the first");
        let old = hold.arrived(true, maps.open());
        assert_eq!(old, Some("old"), "no longer the last one's");
        // The new one is the last by the count while the old one's detach still runs: the
        // ranges stay closed until both are over, whichever SPDK sees last.
        maps.end(R1);
        hold.leaves(maps.close()).expect("no range is shared");
        hold.left(maps.open());
        assert!(!maps.is_open());
        hold.left(maps.open());
        assert!(maps.is_open());
    }

    #[test]
    fn a_detach_that_failed_is_counted_again() {
        let maps = Maps::default();
        let mut hold = one(&maps);
        hold.registered(R1);
        hold.leaves(maps.close()).expect("no range is shared");
        assert!(!maps.is_open());
        assert_eq!(hold.stayed(maps.open()), None);
        assert!(maps.is_open());
        maps.share(R1);
        assert_eq!(hold.leaves(maps.close()), Err(R1), "the last again");
    }

    #[test]
    fn a_range_registered_twice_ends_once_a_registration() {
        let maps = Maps::default();
        let mut hold = one(&maps);
        hold.registered(R1);
        hold.registered(R1);
        maps.share(R1);
        assert_eq!(hold.dropped("last", maps.close()), None);
        assert_eq!(
            hold.ended(R1, maps.close()),
            None,
            "the other registration's is still in"
        );
        maps.end(R1);
        assert_eq!(hold.ended(R1, maps.close()), Some("last"));
    }
}
