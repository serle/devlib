//! The IOVA maps of the EAL's VFIO container, one per range and shared by every reach of it:
//! [`IovaShare`], from [`Eal::share`](crate::Eal::share).
//!
//! DPDK (`rte_dev_dma_map`) and SPDK over the same EAL (`spdk_mem_register`) map into one VFIO
//! type-1 container. The kernel keeps one map per IOVA: the second library's map of a mapped
//! range is answered `EEXIST`, which both libraries skip or log, and either library's unmap
//! takes the range from both. A device then writes into an unmapped page: the IOMMU drops the
//! write and the command's completion still says success (measured: a drive's read of 8 blocks
//! completed with status 0 and left the range untouched).
//!
//! So devlib keeps one record per range in the [`Eal`](crate::Eal), and every reach of a range
//! (devlib-dpdk's [`DmaMap`](crate::DmaMap), devlib-spdk's `Registration`) takes a share of it
//! first. A range that overlaps a mapped one without being it is refused, typed
//! ([`Overlaps`]). Each reach leaves a count of its own mapping with the record, so no
//! library's unmap runs while another reach of the range lives: the last share released drops
//! them all, and the first of those unmaps for every library.
//!
//! The order of those drops matters to DPDK. Its unmap (`container_dma_unmap`) deletes its own
//! record of a user map (one of 256 slots) only once the kernel's unmap succeeds: after SPDK's
//! unmap has cleared the range, DPDK's finds nothing in the kernel and keeps its slot for
//! good. So DPDK's counts drop first and SPDK's after ([`Unmapper::after_others`]).
//!
//! A library may answer success for a map that is already in the container (DPDK over VFIO
//! type 1 logs the kernel's `EEXIST` and answers 0), so the record cannot tell which reach's
//! call made the map, nor see a map made through a raw row. A program that maps a range
//! through a raw row and also reaches it through devlib takes an
//! [`Eal::share`](crate::Eal::share) of it first and leaves its own count there.

use core::fmt;
use core::num::NonZeroUsize;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// What a reach leaves with a range's record until the range's last share is released: a count
/// of its own mapping, whose last drop unmaps.
///
/// When the range had more than one reach, each is told so ([`range_shared`](Self::range_shared))
/// before any is dropped: the first unmap takes the range from the container for every library,
/// so a later one may be refused (DPDK's is: the kernel clears 0 bytes, which DPDK answers as an
/// error), and that refusal is no leak.
///
/// devlib's own reaches implement it (devlib-dpdk's `DmaMap`, devlib-spdk's `Registration`). A
/// program that maps a range through a raw row may keep its own count here too: the record
/// promises only that the value is dropped after the range's last share is released (in the
/// process that started the EAL: a forked child's is forgotten, never dropped), that
/// `range_shared` is called once before any kept value is dropped when the record held more than
/// one reach, and that the values whose [`after_others`](Self::after_others) answers `false`
/// are dropped first, in the order the reaches claimed, and the rest after them, in that order.
pub trait Unmapper: Send + Sync + 'static {
    /// Told, at the range's last release, that the range had other reaches whose unmaps may run
    /// before this one's.
    fn range_shared(&self) {}

    /// Whether this count drops after every count that answers `false`. An unmap that cannot
    /// tell "already unmapped" from its own work answers `true` (SPDK's, which unmaps through
    /// the container's descriptor itself), so the unmaps that keep a record of their own
    /// (DPDK's) run while the kernel still holds the map, and clear that record.
    ///
    /// It answers a constant: a panic here drops the range's counts in no particular order.
    fn after_others(&self) -> bool {
        false
    }
}

pub(crate) type Kept = Box<dyn Unmapper>;

/// Drops the kept counts of a record that is going, each told first when there was more than
/// one: those that answer [`after_others`](Unmapper::after_others) `false` first, then the
/// rest, each pass in the order the reaches came.
pub(crate) fn unmap_all(kept: Vec<Kept>) {
    let shared = kept.len() > 1;
    // Split before any is told, and `first` bound after `last`: a panic in `range_shared` then
    // drops them in the same order.
    let (last, first): (Vec<Kept>, Vec<Kept>) = kept.into_iter().partition(|k| k.after_others());
    if shared {
        first.iter().chain(&last).for_each(|k| k.range_shared());
    }
    drop(first);
    drop(last);
}

/// One reach's place in a range's record.
struct Holder {
    key: u64,
    kept: Option<Kept>,
    released: bool,
}

/// A mapped range of the container, and the reaches of it.
struct Entry {
    at: usize,
    len: usize,
    holders: Vec<Holder>,
    /// Its last reach is ending it: a new claim of the range is refused until it is gone, or
    /// the end failed.
    closing: bool,
    /// It admits no further reach for now.
    closed: bool,
}

impl Entry {
    fn sharers(&self) -> usize {
        self.holders.iter().filter(|h| !h.released).count()
    }

    /// The reaches in it: shares held, and counts parked by shares released.
    fn reaches(&self) -> usize {
        self.holders
            .iter()
            .filter(|h| !h.released || h.kept.is_some())
            .count()
    }

    /// Takes every kept count: the record is going.
    fn into_kept(self) -> Vec<Kept> {
        self.holders.into_iter().filter_map(|h| h.kept).collect()
    }
}

/// Why a range was not shared: it overlaps a mapped range of the container without being it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "{at:#x} + {len:#x} overlaps {mapped_at:#x} + {mapped_len:#x}, mapped already in the EAL's \
     container: a range is mapped whole, once, and shared by every reach of it"
)]
pub struct Overlaps {
    /// The range asked for: its first byte.
    pub at: usize,
    /// Its length.
    pub len: usize,
    /// The mapped range it overlaps: its first byte.
    pub mapped_at: usize,
    /// Its length.
    pub mapped_len: usize,
}

/// Why [`Eal::share`](crate::Eal::share) gave no share.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ShareError {
    /// The range overlaps a mapped one without being it.
    #[error(transparent)]
    Overlaps(#[from] Overlaps),
    /// The range is, or overlaps, only mapped ranges whose last reach is ending the map: a
    /// transient refusal, so that no reach joins a map that is going. Try again once the end is
    /// over.
    #[error(
        "{at:#x} + {len:#x} meets a range its last reach is unmapping: try again once it is gone"
    )]
    Ending {
        /// The range's first byte.
        at: usize,
        /// Its length.
        len: usize,
    },
    /// The range's record admits no further reach for now
    /// ([`Eal::refuse_joins`](crate::Eal::refuse_joins)): its one reach's library is about to
    /// map or unmap it at a device's arrival or removal. Try again once that is over.
    #[error("{at:#x} + {len:#x} is closed to other reaches while its library's devices change")]
    Closed {
        /// The range's first byte.
        at: usize,
        /// Its length.
        len: usize,
    },
    /// The range has more than one reach, so its record was not closed to others
    /// ([`Eal::refuse_joins`](crate::Eal::refuse_joins)).
    #[error("{at:#x} + {len:#x} is shared by {reaches} reaches")]
    Shared {
        /// The range's first byte.
        at: usize,
        /// Its length.
        len: usize,
        /// How many: shares held, and counts left by shares released.
        reaches: usize,
    },
    /// A process that did not start the EAL (a forked child): no record is touched, since a
    /// thread of the parent may have held its lock at the fork.
    #[error("the EAL's records are its starting process's: not shared in a forked child")]
    Forked,
}

/// The records of one EAL's container.
#[derive(Default)]
pub(crate) struct Maps {
    table: Mutex<Table>,
}

#[derive(Default)]
struct Table {
    next: u64,
    entries: Vec<Entry>,
}

impl Maps {
    fn table(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes a share of `at + len`: a new record, or a place in the one of exactly that range,
    /// unless it is closed.
    pub(crate) fn claim(&self, at: usize, len: NonZeroUsize) -> Result<u64, ShareError> {
        let len = len.get();
        let mut table = self.table();
        let end = at.saturating_add(len);
        let met = || {
            let entries = table.entries.iter();
            entries.filter(|e| e.at < end && at < e.at.saturating_add(e.len))
        };
        // One that stays mapped is told before one that is going: the refusal outlasts the end.
        if let Some(other) = met().find(|e| !e.closing && (e.at, e.len) != (at, len)) {
            return Err(ShareError::Overlaps(Overlaps {
                at,
                len,
                mapped_at: other.at,
                mapped_len: other.len,
            }));
        }
        if met().any(|e| e.closing) {
            return Err(ShareError::Ending { at, len });
        }
        let key = table.next;
        table.next += 1;
        let holder = Holder {
            key,
            kept: None,
            released: false,
        };
        match table
            .entries
            .iter_mut()
            .find(|e| (e.at, e.len) == (at, len))
        {
            Some(entry) if entry.closed => return Err(ShareError::Closed { at, len }),
            Some(entry) => entry.holders.push(holder),
            None => table.entries.push(Entry {
                at,
                len,
                holders: vec![holder],
                closing: false,
                closed: false,
            }),
        }
        Ok(key)
    }

    /// Leaves `kept` with the share `key` of the record at `at`.
    pub(crate) fn keep(&self, at: usize, key: u64, kept: Kept) {
        let mut table = self.table();
        let holder = table
            .entries
            .iter_mut()
            .filter(|e| e.at == at)
            .flat_map(|e| e.holders.iter_mut())
            .find(|h| h.key == key);
        if let Some(holder) = holder {
            holder.kept = Some(kept);
            return;
        }
        drop(table);
        // No such share (it cannot be, while its `IovaShare` lives): nothing to keep it for.
        drop(kept);
    }

    /// Closes every record at one of `ats` to further reaches, if each has one reach at most;
    /// otherwise nothing changes, and the first that is shared is the error.
    pub(crate) fn refuse_joins(&self, ats: &[usize]) -> Result<(), ShareError> {
        let mut table = self.table();
        let named = |e: &Entry| ats.contains(&e.at);
        if let Some(shared) = table.entries.iter().find(|e| named(e) && e.reaches() > 1) {
            return Err(ShareError::Shared {
                at: shared.at,
                len: shared.len,
                reaches: shared.reaches(),
            });
        }
        for entry in table.entries.iter_mut().filter(|e| named(e)) {
            entry.closed = true;
        }
        Ok(())
    }

    /// Opens every record at one of `ats` again.
    pub(crate) fn admit_joins(&self, ats: &[usize]) {
        let mut table = self.table();
        for entry in table.entries.iter_mut().filter(|e| ats.contains(&e.at)) {
            entry.closed = false;
        }
    }

    /// How many shares of the record at `at` are held.
    pub(crate) fn sharers(&self, at: usize) -> usize {
        self.table()
            .entries
            .iter()
            .find(|e| e.at == at)
            .map_or(0, Entry::sharers)
    }

    /// Releases the share `key`: when it was the last, the record goes and every kept count
    /// comes back, for the caller to drop outside the lock.
    pub(crate) fn release(&self, at: usize, key: u64) -> Vec<Kept> {
        let mut table = self.table();
        let Some(index) = table.entries.iter().position(|e| e.at == at) else {
            return Vec::new();
        };
        let entry = &mut table.entries[index];
        if let Some(holder) = entry.holders.iter_mut().find(|h| h.key == key) {
            holder.released = true;
        }
        if entry.sharers() > 0 {
            return Vec::new();
        }
        table.entries.swap_remove(index).into_kept()
    }

    /// Marks the record at `at` as ending, if no reach but `key` is in it, held or with its
    /// count parked: until [`remove`](Self::remove) or [`reopen`](Self::reopen), a claim of the
    /// range is refused. Otherwise nothing changes, and the number of other reaches is the
    /// error. A parked count of another reach refuses too: its unmap would run after the end's,
    /// out of [`unmap_all`]'s order.
    pub(crate) fn close_alone(&self, at: usize, key: u64) -> Result<(), usize> {
        let mut table = self.table();
        let Some(entry) = table.entries.iter_mut().find(|e| e.at == at) else {
            return Ok(());
        };
        let others = entry
            .holders
            .iter()
            .filter(|h| h.key != key && (!h.released || h.kept.is_some()))
            .count();
        if others > 0 {
            return Err(others);
        }
        entry.closing = true;
        Ok(())
    }

    /// The end of the record at `at` failed: it takes claims again.
    pub(crate) fn reopen(&self, at: usize) {
        if let Some(entry) = self.table().entries.iter_mut().find(|e| e.at == at) {
            entry.closing = false;
        }
    }

    /// Takes the record at `at` away: every kept count comes back, for the caller to drop
    /// outside the lock.
    pub(crate) fn remove(&self, at: usize) -> Vec<Kept> {
        let mut table = self.table();
        match table.entries.iter().position(|e| e.at == at) {
            Some(index) => table.entries.swap_remove(index).into_kept(),
            None => Vec::new(),
        }
    }
}

impl fmt::Debug for Maps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let table = self.table();
        f.debug_list()
            .entries(
                table
                    .entries
                    .iter()
                    .map(|e| (e.at, e.len, e.sharers(), e.holders.len())),
            )
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{self, AssertUnwindSafe};
    use std::sync::{Arc, Barrier, Mutex};
    use std::thread;

    use super::*;

    /// A kept count that records its drop; `last` as SPDK's.
    struct Unmaps(&'static str, bool, Arc<Mutex<Vec<&'static str>>>);

    impl Unmapper for Unmaps {
        fn range_shared(&self) {
            self.2.lock().unwrap().push("told");
        }

        fn after_others(&self) -> bool {
            self.1
        }
    }

    impl Drop for Unmaps {
        fn drop(&mut self) {
            self.2.lock().unwrap().push(self.0);
        }
    }

    fn n(len: usize) -> NonZeroUsize {
        NonZeroUsize::new(len).unwrap()
    }

    #[test]
    fn a_range_is_shared_whole_and_its_unmaps_wait_for_the_last_release_dpdk_s_first() {
        let maps = Maps::default();
        let log = Arc::new(Mutex::new(Vec::new()));
        // SPDK claims first, DPDK second: the drops still run DPDK's first.
        let spdk = maps
            .claim(0x20_0000, n(0x20_0000))
            .expect("the first reach");
        maps.keep(0x20_0000, spdk, Box::new(Unmaps("spdk", true, log.clone())));
        let dpdk = maps
            .claim(0x20_0000, n(0x20_0000))
            .expect("the same range is shared");
        maps.keep(
            0x20_0000,
            dpdk,
            Box::new(Unmaps("dpdk", false, log.clone())),
        );
        assert_eq!(maps.sharers(0x20_0000), 2);

        // A range over part of it, or more than it, is refused; one beside it is not.
        let over = maps
            .claim(0x20_0000, n(0x40_0000))
            .expect_err("more than the range");
        assert_eq!(
            over,
            ShareError::Overlaps(Overlaps {
                at: 0x20_0000,
                len: 0x40_0000,
                mapped_at: 0x20_0000,
                mapped_len: 0x20_0000
            })
        );
        maps.claim(0x30_0000, n(0x1000)).expect_err("inside it");
        maps.claim(0x10_0000, n(0x10_0001))
            .expect_err("one byte into it");
        let beside = maps.claim(0x40_0000, n(0x20_0000)).expect("beside it");

        // The first release drops nothing: the other reach still uses the range.
        assert!(maps.release(0x20_0000, spdk).is_empty());
        assert!(log.lock().unwrap().is_empty());
        assert_eq!(maps.sharers(0x20_0000), 1);
        // The last drops both, the released reach's too, DPDK's before SPDK's.
        let kept = maps.release(0x20_0000, dpdk);
        assert_eq!(kept.len(), 2);
        unmap_all(kept);
        assert_eq!(*log.lock().unwrap(), ["told", "told", "dpdk", "spdk"]);
        assert_eq!(maps.sharers(0x20_0000), 0);
        // The range may be mapped again, and over the old one.
        maps.claim(0x20_0000, n(0x20_0000)).expect("mapped again");
        assert!(maps.release(0x40_0000, beside).is_empty());
    }

    /// A kept count that panics when told the range was shared.
    struct Panics(Arc<Mutex<Vec<&'static str>>>);

    impl Unmapper for Panics {
        fn range_shared(&self) {
            panic!("told");
        }
    }

    impl Drop for Panics {
        fn drop(&mut self) {
            self.0.lock().unwrap().push("dpdk");
        }
    }

    #[test]
    fn a_panic_at_being_told_leaves_the_drops_in_order() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let kept: Vec<Kept> = vec![
            Box::new(Unmaps("spdk", true, log.clone())),
            Box::new(Panics(log.clone())),
        ];
        let told = panic::catch_unwind(AssertUnwindSafe(|| unmap_all(kept)));
        assert!(told.is_err());
        assert_eq!(*log.lock().unwrap(), ["dpdk", "spdk"]);
    }

    #[test]
    fn a_range_over_one_that_is_ending_is_refused_for_a_moment() {
        let maps = Maps::default();
        let going = maps.claim(0x20_0000, n(0x20_0000)).unwrap();
        let stays = maps.claim(0x40_0000, n(0x20_0000)).unwrap();
        maps.close_alone(0x20_0000, going).expect("its one reach");
        let (at, len) = (0x10_0000, 0x20_0000);
        let over = maps.claim(at, n(len)).expect_err("half of it is ending");
        assert_eq!(over, ShareError::Ending { at, len });
        // Over a range that stays as well, the refusal is the one that outlasts the end.
        let both = maps.claim(at, n(0x40_0000)).expect_err("over both");
        assert!(matches!(both, ShareError::Overlaps(o) if o.mapped_at == 0x40_0000));
        assert!(maps.release(0x40_0000, stays).is_empty());
    }

    #[test]
    fn a_record_is_joined_only_by_its_own_range() {
        let maps = Maps::default();
        let whole = maps.claim(0x20_0000, n(0x40_0000)).expect("4 MiB");
        // The same first byte with another length is an overlap, not a join.
        let ShareError::Overlaps(other) = maps
            .claim(0x20_0000, n(0x20_0000))
            .expect_err("a part of the range")
        else {
            panic!("an overlap");
        };
        assert_eq!(other.mapped_len, 0x40_0000);
        maps.claim(0x40_0000, n(0x20_0000))
            .expect_err("inside the range, after a refused join");
        let second = maps.claim(0x20_0000, n(0x40_0000)).expect("joined");
        assert_eq!(maps.sharers(0x20_0000), 2);
        assert!(maps.release(0x20_0000, whole).is_empty());
        assert!(maps.release(0x20_0000, second).is_empty(), "nothing kept");
    }

    #[test]
    fn an_end_alone_is_refused_while_another_reach_is_held_or_parked() {
        let maps = Maps::default();
        let log = Arc::new(Mutex::new(Vec::new()));
        let first = maps.claim(0x20_0000, n(0x20_0000)).unwrap();
        maps.keep(
            0x20_0000,
            first,
            Box::new(Unmaps("first", false, log.clone())),
        );
        let second = maps.claim(0x20_0000, n(0x20_0000)).unwrap();
        assert_eq!(maps.close_alone(0x20_0000, second).err(), Some(1));
        // Released, the first's count is parked: its unmap would run after the end's.
        assert!(maps.release(0x20_0000, first).is_empty());
        assert_eq!(
            maps.close_alone(0x20_0000, second).err(),
            Some(1),
            "a parked count"
        );
        unmap_all(maps.release(0x20_0000, second));
        assert_eq!(*log.lock().unwrap(), ["first"], "one kept: nothing to tell");

        // A record whose only other reach kept nothing (released) ends alone.
        let lone = maps.claim(0x20_0000, n(0x20_0000)).unwrap();
        let passing = maps.claim(0x20_0000, n(0x20_0000)).unwrap();
        assert!(maps.release(0x20_0000, passing).is_empty());
        maps.close_alone(0x20_0000, lone).expect("alone");
        // While it ends, the range is not claimed, typed as transient; after a failed end it
        // is claimed again.
        assert_eq!(
            maps.claim(0x20_0000, n(0x20_0000)).err(),
            Some(ShareError::Ending {
                at: 0x20_0000,
                len: 0x20_0000
            })
        );
        maps.reopen(0x20_0000);
        let third = maps.claim(0x20_0000, n(0x20_0000)).expect("open again");
        assert!(maps.release(0x20_0000, third).is_empty());
        maps.close_alone(0x20_0000, lone).expect("alone again");
        assert!(maps.remove(0x20_0000).is_empty());
        assert_eq!(maps.sharers(0x20_0000), 0);
    }

    #[test]
    fn a_closed_record_admits_no_reach_until_it_is_opened() {
        let maps = Maps::default();
        let log = Arc::new(Mutex::new(Vec::new()));
        // A shared record is not closed; one reach's is, held or parked. All or none: a shared
        // one among them leaves the other open.
        let first = maps.claim(0x40_0000, n(0x20_0000)).unwrap();
        maps.keep(
            0x40_0000,
            first,
            Box::new(Unmaps("first", false, log.clone())),
        );
        let second = maps.claim(0x40_0000, n(0x20_0000)).unwrap();
        let other = maps.claim(0x80_0000, n(0x20_0000)).unwrap();
        assert_eq!(
            maps.refuse_joins(&[0x80_0000, 0x40_0000]),
            Err(ShareError::Shared {
                at: 0x40_0000,
                len: 0x20_0000,
                reaches: 2
            })
        );
        let joined = maps.claim(0x80_0000, n(0x20_0000)).expect("left open");
        assert!(maps.release(0x80_0000, joined).is_empty());
        assert!(maps.release(0x40_0000, second).is_empty());
        maps.refuse_joins(&[0x80_0000, 0x40_0000])
            .expect("one reach each: the released shares kept nothing");
        for at in [0x40_0000, 0x80_0000] {
            assert_eq!(
                maps.claim(at, n(0x20_0000)).err(),
                Some(ShareError::Closed { at, len: 0x20_0000 })
            );
        }
        maps.admit_joins(&[0x80_0000]);
        let joined = maps.claim(0x80_0000, n(0x20_0000)).expect("open again");
        assert!(maps.release(0x80_0000, joined).is_empty());
        maps.claim(0x40_0000, n(0x20_0000))
            .expect_err("the other is closed still");
        assert!(maps.release(0x80_0000, other).is_empty());
        unmap_all(maps.release(0x40_0000, first));
        maps.refuse_joins(&[0x40_0000]).expect("no record");
        maps.claim(0x40_0000, n(0x20_0000))
            .expect("a new record is open");
        assert_eq!(*log.lock().unwrap(), ["first"]);
    }

    #[test]
    fn a_join_and_a_close_at_once_never_both_succeed() {
        let maps = Maps::default();
        let _owner = maps.claim(0x20_0000, n(0x20_0000)).unwrap();
        let both = Barrier::new(2);
        for _ in 0..if cfg!(miri) { 20 } else { 5_000 } {
            let (joined, closed) = thread::scope(|s| {
                let join = s.spawn(|| {
                    both.wait();
                    maps.claim(0x20_0000, n(0x20_0000))
                });
                both.wait();
                let closed = maps.refuse_joins(&[0x20_0000]);
                (join.join().unwrap(), closed)
            });
            match (joined, closed) {
                (Ok(key), Err(ShareError::Shared { .. })) => {
                    assert!(maps.release(0x20_0000, key).is_empty());
                }
                (Err(ShareError::Closed { .. }), Ok(())) => maps.admit_joins(&[0x20_0000]),
                other => panic!("exactly one succeeds: {other:?}"),
            }
        }
    }
}
