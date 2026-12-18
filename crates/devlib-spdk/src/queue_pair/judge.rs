//! Whose word ended a command: [`Completion`], and the pair's [`Core`], which stamps each
//! command with the controller's reset count and judges each software abort against the
//! epoch (the `spdk_reset` spec, model-checked: a part ends only at the controller's word).

use core::cell::{Cell, OnceCell, RefCell, UnsafeCell};
use core::ffi::c_void;
use core::fmt;
use core::mem;
use core::ops::Deref;
use core::ptr::NonNull;

use devlib::lease::{self, Ended, Lease};

use crate::abi;
use crate::memory_domain::Asked;
use crate::resets::{Hold, InHandler, Mark, PairWord, Resets};

/// How a command ended, and whose word that is.
///
/// | `ended` | Where it came from |
/// |---|---|
/// | [`Ended::Device`] | the controller wrote the completion |
/// | [`Ended::DestroyAcked`] | an abort after this pair's own Delete SQ, which the controller acknowledged; over a fabric, any abort SPDK makes, each after the connection's teardown |
/// | [`Ended::Reset`] | SPDK's abort of a command submitted before a reset whose `CSTS.RDY = 0` was read ([`Controller::reset`](crate::Controller::reset)) |
///
/// A software abort that none of those covers is not handed back: the part stays the
/// device's, and the pair holds it until a reset covers it (handed back then, at a poll) or
/// the pair is dropped (abandoned, still booked).
#[derive(Clone, Copy)]
pub struct Completion {
    /// The completion as SPDK gave it.
    pub cpl: abi::spdk_nvme_cpl,
    /// Whose word ended the command.
    pub ended: Ended,
}

impl Completion {
    /// The completion's status, in its fields.
    #[must_use]
    pub const fn status(&self) -> abi::spdk_nvme_status {
        self.cpl.status()
    }

    /// Whose word ended the command.
    #[must_use]
    pub const fn ended(&self) -> Ended {
        self.ended
    }
}

impl fmt::Debug for Completion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Completion")
            .field("status", &format_args!("{:#06x}", self.cpl.status_raw))
            .field("cid", &self.cpl.cid)
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

/// The pair's [`Core`], owned through a raw pointer from `Box::into_raw`: the door's handle
/// is that same pointer, and a move of the owner moves only the pointer, so it does not claim
/// the core exclusively (as a moved `Box` would) under the handle's readers.
pub(super) struct CoreBox(NonNull<Core>);

impl CoreBox {
    /// Owns `core`.
    pub(super) fn new(core: Core) -> Self {
        Self(NonNull::from(Box::leak(Box::new(core))))
    }

    /// The handle the door gives the trampolines.
    pub(super) fn handle(&self) -> *mut () {
        self.0.as_ptr().cast()
    }
}

impl Deref for CoreBox {
    type Target = Core;
    fn deref(&self) -> &Core {
        // SAFETY: the core is live until this value drops it, and is only ever shared.
        unsafe { self.0.as_ref() }
    }
}

impl Drop for CoreBox {
    fn drop(&mut self) {
        // SAFETY: the allocation `new` leaked, freed this once.
        drop(unsafe { Box::from_raw(self.0.as_ptr()) });
    }
}

/// What the pair's trampolines reach through the door's handle: the driver's pair, the
/// controller's resets, the stamp of each lease, and the software aborts held back.
pub(super) struct Core {
    pub(super) qpair: NonNull<abi::spdk_nvme_qpair>,
    /// The controller's, in the controller's shared allocation: the pair holds a count.
    resets: NonNull<Resets>,
    /// This pair's word in the controller's resets, set while it stamps and submits.
    word: PairWord,
    stamps: Box<[Cell<u64>]>,
    /// This pair's own Delete SQ was acknowledged.
    pub(super) acked: Cell<bool>,
    /// Software aborts not yet covered: each lease's context, and its completion.
    held: RefCell<Vec<(*mut c_void, abi::spdk_nvme_cpl)>>,
    /// Each lease's extended options, made at the pair's first extended submit: SPDK reads
    /// them until the command ends, so they live beside the lease, in the boxed core.
    ext: OnceCell<Box<[UnsafeCell<abi::spdk_nvme_ns_cmd_ext_io_opts>]>>,
    /// The controller's transport's memory domain, as the controller last answered it: kept
    /// while its reset generation is the controller's.
    pub(super) asked: Cell<Option<Asked>>,
}

impl Core {
    /// The core of a pair of `slots` leases.
    ///
    /// Over a fabric (`pcie` false) every abort SPDK makes follows the connection's teardown
    /// (the TCP socket closed; the RDMA queue pair moved to its error state and quiet, in
    /// `nvme_rdma_qpair_disconnected`), after which the far end reaches none of this host's
    /// memory: the teardown is the word, and the pair counts as acknowledged from the start.
    pub(super) fn new(
        qpair: NonNull<abi::spdk_nvme_qpair>,
        resets: &Resets,
        slots: usize,
        pcie: bool,
    ) -> Self {
        Self {
            qpair,
            resets: NonNull::from(resets),
            word: resets.register(),
            stamps: (0..slots).map(|_| Cell::new(0)).collect(),
            acked: Cell::new(!pcie),
            held: RefCell::new(Vec::new()),
            ext: OnceCell::new(),
            asked: Cell::new(None),
        }
    }

    /// The extended options of `lease`'s slot, set to name `domain` and its context with
    /// `flags`: good until the pair's core is dropped, which is after the command ends.
    /// `None` for a slot the pair does not have.
    pub(super) fn ext_opts(
        &self,
        lease: &Lease,
        domain: *mut abi::spdk_memory_domain,
        context: *mut c_void,
        flags: u32,
    ) -> Option<*mut abi::spdk_nvme_ns_cmd_ext_io_opts> {
        let slots = self.ext.get_or_init(|| {
            (0..self.stamps.len())
                .map(|_| UnsafeCell::new(abi::spdk_nvme_ns_cmd_ext_io_opts::sized()))
                .collect()
        });
        let cell = slots.get(lease.slot())?;
        let mut opts = abi::spdk_nvme_ns_cmd_ext_io_opts::sized();
        opts.memory_domain = domain;
        opts.memory_domain_ctx = context;
        opts.io_flags = flags;
        // SAFETY: the slot's lease was taken just now: no command of it is out, so nothing
        // reads its options, and this thread is the pair's.
        unsafe { *cell.get() = opts };
        Some(cell.get())
    }

    fn resets(&self) -> &Resets {
        // SAFETY: the controller's resets live while a count of it is held, and the pair
        // holds one for as long as its core lives.
        unsafe { self.resets.as_ref() }
    }

    /// The hold a submit of the pair is made under, and the stamp read under it: no reset
    /// begins until the hold is dropped, after the submit, so a command stamped under it is
    /// never submitted after a reset that began later. Refused [`InHandler`] inside a handler
    /// of another pair of the controller.
    pub(super) fn hold_submit(&self) -> Result<(u64, Hold<'_>), InHandler> {
        self.resets().stamp(&self.word)
    }

    /// The hold a poll of the pair is made under; refused as [`hold_submit`](Self::hold_submit).
    pub(super) fn hold(&self) -> Result<Hold<'_>, InHandler> {
        self.resets().enter(&self.word)
    }

    /// Records the stamp [`hold_submit`](Self::hold_submit) read on the lease just started.
    pub(super) fn stamp(&self, lease: &Lease, stamp: u64) {
        if let Some(cell) = self.stamps.get(lease.slot()) {
            cell.set(stamp);
        }
    }

    /// Marks this thread as running this pair's handler, while the answer lives.
    pub(super) fn mark_handler(&self) -> Mark {
        self.resets().mark(Some(&self.word))
    }

    /// Whether this thread may not free the pair: it runs a handler of another pair of the
    /// controller, a callback under its admin queue, or its reset (the owner's rule).
    pub(super) fn refused_here(&self) -> bool {
        self.resets().refuses(Some(&self.word))
    }

    /// How many software aborts are held.
    pub(super) fn held(&self) -> usize {
        self.held.borrow().len()
    }

    /// The verdict on a completion of the lease in `slot`: `None` for a software abort no
    /// controller word covers yet.
    fn judge(&self, slot: usize, cpl: abi::spdk_nvme_cpl) -> Option<Completion> {
        let ended = match cpl.ended() {
            Ended::Synthesized if self.acked.get() => Ended::DestroyAcked,
            Ended::Synthesized => {
                let stamp = self.stamps.get(slot).map_or(u64::MAX, Cell::get);
                if self.resets().covers(stamp) {
                    Ended::Reset
                } else {
                    return None;
                }
            }
            other => other,
        };
        Some(Completion { cpl, ended })
    }

    /// Hands each held abort that a controller word now covers to `arrive`, oldest first,
    /// and keeps the rest.
    pub(super) fn release<T, const N: usize>(
        &self,
        mut arrive: impl FnMut(*mut c_void, Completion),
    ) {
        let held = mem::take(&mut *self.held.borrow_mut());
        let mut kept = Vec::new();
        for (context, cpl) in held {
            // SAFETY: the context is a lease of this pair's table, still out (held).
            let slot = unsafe { lease::slot_of::<T, Completion, N>(context) };
            match self.judge(slot, cpl) {
                Some(completion) => arrive(context, completion),
                None => kept.push((context, cpl)),
            }
        }
        self.held.borrow_mut().extend(kept);
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        self.resets().unregister(&self.word);
    }
}

/// Judges a completion from the driver: the completion to end its lease with, or `None` when
/// it was held.
///
/// # Safety
///
/// `context` is a lease of a pair whose door's handle is its [`Core`], on the pair's thread.
pub(super) unsafe fn judged<T, const N: usize>(
    context: *mut c_void,
    cpl: abi::spdk_nvme_cpl,
) -> Option<Completion> {
    // SAFETY: by this function's contract.
    let core = unsafe { lease::handle_of::<T, Completion, N>(context) }.cast::<Core>();
    // SAFETY: the handle is the pair's boxed core, live while the pair is.
    let core = unsafe { &*core };
    // SAFETY: as above.
    let slot = unsafe { lease::slot_of::<T, Completion, N>(context) };
    let verdict = core.judge(slot, cpl);
    if verdict.is_none() {
        core.held.borrow_mut().push((context, cpl));
    }
    verdict
}

#[cfg(test)]
mod tests {
    use core::ptr::NonNull;

    use devlib::lease::{Door, Ended, Leases};

    use super::{Completion, Core, CoreBox, judged};
    use crate::abi;
    use crate::resets::Resets;

    /// A completion with status code `sc` (generic type): 7 and 8 are SPDK's aborts.
    fn cpl(sc: u16) -> abi::spdk_nvme_cpl {
        abi::spdk_nvme_cpl {
            status_raw: sc << 1,
            ..Default::default()
        }
    }

    /// The pair's shape: the door's handle is the core, and both move with their owner.
    struct Owner {
        core: CoreBox,
        door: Door<u32, 4, Completion>,
    }

    fn owner(resets: &Resets, pcie: bool) -> Owner {
        let core = CoreBox::new(Core::new(NonNull::dangling(), resets, 4, pcie));
        let door = Door::new(Leases::new());
        door.set_handle(core.handle());
        // Moved, as `QueuePair::new` moves its fields into the pair it returns.
        Owner { core, door }
    }

    #[test]
    fn a_handler_may_free_only_its_own_pair_and_a_dropped_core_leaves_the_registry() {
        let resets = Resets::default();
        let (p, q) = (owner(&resets, true), owner(&resets, true));
        assert!(!p.core.refused_here() && !q.core.refused_here());
        let handler = p.core.mark_handler();
        assert!(!p.core.refused_here(), "a handler's own pair");
        assert!(q.core.refused_here(), "a sibling: kept, not freed");
        assert!(q.core.hold_submit().is_err() && q.core.hold().is_err());
        drop(handler);
        assert!(!q.core.refused_here());
        // As `close` and the drop do once the free has run: the core goes, and its word
        // leaves the controller's registry, so no reset scans it again.
        for pair in [&p, &q] {
            pair.door.end(|| (), |_, _| {});
        }
        drop((p, q));
        assert_eq!(resets.registered(), 0);
    }

    #[test]
    fn a_device_word_ends_its_lease_and_a_software_abort_waits_for_a_covering_reset() {
        let resets = Resets::default();
        let pair = owner(&resets, true);
        let mut contexts = Vec::new();
        for value in 0..3 {
            let lease = pair.door.lend(value).expect("room");
            let (stamp, held) = pair.core.hold_submit().expect("not in a handler");
            pair.core.stamp(&lease, stamp);
            contexts.push(pair.door.context(&lease));
            drop(held);
            pair.door.settle(lease, 0).expect("submitted");
        }
        // SAFETY: a lease of this owner's table, whose door's handle is its core.
        let device = unsafe { judged::<u32, 4>(contexts[0], cpl(0)) };
        assert_eq!(device.map(|c| c.ended), Some(Ended::Device));
        // SAFETY: as above.
        let held = unsafe { judged::<u32, 4>(contexts[1], cpl(8)) };
        assert!(held.is_none(), "no word covers a software abort yet");
        assert_eq!(pair.core.held(), 1);
        // A reset begins after the submits and reads the controller quiet.
        let generation = resets.begin().expect("no reset under way");
        resets.quiet(generation);
        let mut released = Vec::new();
        pair.core
            .release::<u32, 4>(|context, completion| released.push((context, completion.ended)));
        assert_eq!(released, [(contexts[1], Ended::Reset)]);
        assert_eq!(pair.core.held(), 0);
        // A command stamped after the reset began is not covered by it.
        let lease = pair.door.lend(9).expect("room");
        let (stamp, held) = pair.core.hold_submit().expect("not in a handler");
        pair.core.stamp(&lease, stamp);
        let late = pair.door.context(&lease);
        drop(held);
        pair.door.settle(lease, 0).expect("submitted");
        // SAFETY: as above.
        assert!(unsafe { judged::<u32, 4>(late, cpl(7)) }.is_none());
        // The pair's own Delete SQ acknowledged: every abort is that word.
        pair.core.acked.set(true);
        // SAFETY: as above.
        let acked = unsafe { judged::<u32, 4>(contexts[2], cpl(7)) };
        assert_eq!(acked.map(|c| c.ended), Some(Ended::DestroyAcked));
        pair.core.release::<u32, 4>(|_, completion| {
            assert_eq!(completion.ended, Ended::DestroyAcked);
        });
        assert_eq!(pair.core.held(), 0);
        assert!(
            pair.door.end(|| (), |_, _| {}),
            "the table ends, its slots freed"
        );
    }

    #[test]
    fn each_lease_s_extended_options_are_its_own_and_hold_still() {
        let resets = Resets::default();
        let pair = owner(&resets, false);
        let (one, two) = (
            pair.door.lend(1).expect("room"),
            pair.door.lend(2).expect("room"),
        );
        let domain = |n: usize| core::ptr::without_provenance_mut(n);
        let context = |n: usize| core::ptr::without_provenance_mut(n);
        let first = pair
            .core
            .ext_opts(&one, domain(0x10), context(0x11), 1)
            .expect("a slot");
        let second = pair
            .core
            .ext_opts(&two, domain(0x20), context(0x21), 2)
            .expect("a slot");
        assert_ne!(first, second);
        // SPDK reads the first command's options after the second is written: unchanged.
        // SAFETY: the slot's options live in the core, and nothing writes them meanwhile.
        let read = unsafe { &*first };
        assert_eq!(
            (
                read.memory_domain.addr(),
                read.memory_domain_ctx.addr(),
                read.io_flags
            ),
            (0x10, 0x11, 1)
        );
        // SAFETY: as above.
        assert_eq!(unsafe { &*second }.io_flags, 2);
        // Neither command is made: both leases come back, and the table ends.
        for lease in [one, two] {
            pair.door.settle(lease, -1).expect_err("refused");
        }
        assert!(pair.door.end(|| (), |_, _| {}), "the table ends");
    }

    #[test]
    fn over_a_fabric_an_abort_is_the_teardowns_word() {
        let resets = Resets::default();
        let pair = owner(&resets, false);
        let lease = pair.door.lend(1).expect("room");
        let (stamp, held) = pair.core.hold_submit().expect("not in a handler");
        pair.core.stamp(&lease, stamp);
        let context = pair.door.context(&lease);
        drop(held);
        pair.door.settle(lease, 0).expect("submitted");
        // SAFETY: a lease of this owner's table, whose door's handle is its core.
        let ended = unsafe { judged::<u32, 4>(context, cpl(8)) }.map(|c| c.ended);
        assert_eq!(ended, Some(Ended::DestroyAcked));
        assert!(
            pair.door.end(|| (), |_, _| {}),
            "the table ends, its slots freed"
        );
    }
}
