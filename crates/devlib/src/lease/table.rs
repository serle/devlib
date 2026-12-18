//! The lease table: the one record of "lent to the device until completed".
//!
//! A slot holds what the caller lent (`T`: a buffer's token, a tag, both) from the moment a
//! submit takes it until the device gives it back. The slot's address, or its index and
//! generation as a 64-bit key, is the context the library carries. The storage has a fixed
//! capacity `N` and is allocated once, when the table is made; nothing allocates on the path
//! of a lease.

use core::any::Any;
use core::cell::{Cell, UnsafeCell};
use core::ffi::c_void;
use core::marker::PhantomData;
use core::mem::{MaybeUninit, offset_of};
use core::ptr::NonNull;

use super::ledger::{Ledger, Status};

pub(super) const NIL: u32 = u32::MAX;
const FREE: u8 = 0;
/// With the device.
const OUT: u8 = 1;
/// Given back, and not yet handed to the consumer.
const DONE: u8 = 2;

#[repr(C)]
struct Slot<T, S> {
    index: u32,
    state: Cell<u8>,
    generation: Cell<u64>,
    next: Cell<u32>,
    status: Cell<MaybeUninit<S>>,
    lent: UnsafeCell<MaybeUninit<T>>,
}

/// The table. Every field a callback writes is a `Cell`: the table is only ever reached
/// through shared references, so a callback that arrives while a method of the owner is
/// running aliases nothing exclusive.
#[repr(C)]
pub(super) struct Table<T, S, const N: usize> {
    free: Cell<u32>,
    done_head: Cell<u32>,
    done_tail: Cell<u32>,
    out: Cell<u32>,
    /// Above 0 while a declared dispatch point of the owner is running.
    pub(super) depth: Cell<u32>,
    pub(super) in_handler: Cell<bool>,
    pub(super) poisoned: Cell<bool>,
    /// Set while an owner has taken the table and has not ended: the library may hold
    /// contexts into it.
    pub(super) held: Cell<bool>,
    /// Set by an owner whose end left the library's object alive: the end then keeps the
    /// slots and what is out, held for good.
    pub(super) kept: Cell<bool>,
    /// The handler of the running dispatch point, or null: `*mut H`, type-erased.
    pub(super) handler: Cell<*mut ()>,
    /// A word of the owner's own, for a submit from inside a callback: the library's object.
    pub(super) handle: Cell<*mut ()>,
    /// This table's own address with the provenance of the whole table, set by the owner.
    origin: Cell<*const u8>,
    panic: Cell<Option<Box<dyn Any + Send>>>,
    pub(super) undeclared: Cell<u64>,
    /// The count of `undeclared` the owner last reported.
    pub(super) undeclared_told: Cell<u64>,
    pub(super) refused_drops: Cell<u64>,
    lent_n: Cell<u64>,
    returned: Cell<u64>,
    refused_back: Cell<u64>,
    abandoned: Cell<u64>,
    stray: Cell<u64>,
    slots: [Slot<T, S>; N],
}

/// The ledger's counters are kept in checked builds; `out` and `undeclared` always.
#[inline(always)]
fn bump(c: &Cell<u64>) {
    if Ledger::COUNTED {
        c.set(c.get() + 1);
    }
}

impl<T, S: Copy, const N: usize> Table<T, S, N> {
    /// How many low bits of a key hold the slot's index; the rest hold its generation.
    const INDEX_BITS: u32 = usize::BITS - (N.saturating_sub(1)).leading_zeros();
    /// The generations a key can tell apart: at least 2^32, since `N` is below 2^32.
    const GENERATIONS: u64 = u64::MAX >> Self::INDEX_BITS;

    fn new() -> Self {
        assert!(
            N > 0 && N < NIL as usize,
            "a lease table holds between 1 and u32::MAX - 1 leases"
        );
        let mut index = 0_u32;
        Self {
            free: Cell::new(0),
            done_head: Cell::new(NIL),
            done_tail: Cell::new(NIL),
            out: Cell::new(0),
            depth: Cell::new(0),
            in_handler: Cell::new(false),
            poisoned: Cell::new(false),
            held: Cell::new(false),
            kept: Cell::new(false),
            handler: Cell::new(core::ptr::null_mut()),
            handle: Cell::new(core::ptr::null_mut()),
            origin: Cell::new(core::ptr::null()),
            panic: Cell::new(None),
            undeclared: Cell::new(0),
            undeclared_told: Cell::new(0),
            refused_drops: Cell::new(0),
            lent_n: Cell::new(0),
            returned: Cell::new(0),
            refused_back: Cell::new(0),
            abandoned: Cell::new(0),
            stray: Cell::new(0),
            slots: core::array::from_fn(|_| {
                let at = index;
                index += 1;
                Slot {
                    index: at,
                    state: Cell::new(FREE),
                    generation: Cell::new(0),
                    next: Cell::new(if at as usize + 1 == N { NIL } else { at + 1 }),
                    status: Cell::new(MaybeUninit::uninit()),
                    lent: UnsafeCell::new(MaybeUninit::uninit()),
                }
            }),
        }
    }

    /// Records where the table is, once it can no longer move (the owner borrows it).
    pub(super) fn pin(&self) {
        self.origin.set(core::ptr::from_ref(self).cast());
    }

    pub(super) fn out(&self) -> u32 {
        self.out.get()
    }

    /// Starts a lease: moves `lent` into a free slot. `Err(lent)` when every slot is taken.
    #[inline]
    pub(super) fn lend(&self, lent: T) -> Result<u32, T> {
        self.lend_marked(lent, |_| ())
    }

    /// As [`lend`](Self::lend), with `mark` given the value once the table holds it, before
    /// the slot is out: no completion can reach it yet.
    pub(super) fn lend_marked(&self, lent: T, mark: impl FnOnce(&mut T)) -> Result<u32, T> {
        let index = self.free.get();
        if index == NIL {
            return Err(lent);
        }
        let slot = &self.slots[index as usize];
        self.free.set(slot.next.get());
        // SAFETY: the slot is free, so nothing reads its value, and one thread uses the table.
        let held = unsafe { &mut *slot.lent.get() };
        mark(held.write(lent));
        slot.state.set(OUT);
        self.out.set(self.out.get() + 1);
        bump(&self.lent_n);
        Ok(index)
    }

    /// The context pointer for slot `index`: the slot's address, with the provenance of the
    /// whole table, so that a callback can walk from it back to the table.
    #[inline]
    pub(super) fn context(&self, index: u32) -> *mut c_void {
        let at = offset_of!(Self, slots) + index as usize * size_of::<Slot<T, S>>();
        debug_assert!(!self.origin.get().is_null(), "the owner pinned the table");
        // SAFETY: inside the table, whose address `pin` recorded.
        unsafe { self.origin.get().add(at).cast_mut().cast() }
    }

    /// The 64-bit key for slot `index`: its index in the low bits and its generation in all
    /// the others. For a library that carries a number, not a pointer.
    #[inline]
    pub(super) fn key(&self, index: u32) -> u64 {
        let generation = self.slots[index as usize].generation.get();
        generation << Self::INDEX_BITS | u64::from(index)
    }

    /// The table and slot index a context pointer names.
    ///
    /// # Safety
    ///
    /// `context` came from [`context`](Self::context) of a table of this type that is still
    /// borrowed by its owner.
    #[inline]
    pub(super) unsafe fn of_context<'a>(context: *mut c_void) -> (&'a Self, u32) {
        let slot = context.cast_const().cast::<Slot<T, S>>();
        // SAFETY: by the contract, a slot of a live table; `index` is never written after
        // `new`.
        let index = unsafe { (*slot).index };
        let at = offset_of!(Self, slots) + index as usize * size_of::<Slot<T, S>>();
        // SAFETY: the pointer has the whole table's provenance (`context`), so the table's
        // start is in bounds of it.
        let table = unsafe { slot.cast::<u8>().sub(at) }.cast::<Self>();
        // SAFETY: the table is live by the contract, and reached only by shared references.
        (unsafe { &*table }, index)
    }

    /// The device gave slot `index` back with `status`. False, and counted, when the slot is
    /// not out: a second callback for one command.
    #[inline]
    pub(super) fn arrive(&self, index: u32, status: S) -> bool {
        let slot = &self.slots[index as usize];
        if slot.state.get() != OUT {
            bump(&self.stray);
            return false;
        }
        slot.state.set(DONE);
        slot.status.set(MaybeUninit::new(status));
        self.out.set(self.out.get() - 1);
        true
    }

    /// Whether slot `index` is with the device.
    #[inline]
    pub(super) fn is_out(&self, index: u32) -> bool {
        self.slots[index as usize].state.get() == OUT
    }

    /// As [`arrive`](Self::arrive), by key: also refuses a key of an earlier generation.
    #[inline]
    pub(super) fn arrive_key(&self, key: u64, status: S) -> Option<u32> {
        let index = key & !(Self::GENERATIONS << Self::INDEX_BITS);
        let generation = key >> Self::INDEX_BITS;
        let known = usize::try_from(index)
            .ok()
            .and_then(|at| self.slots.get(at))
            .is_some_and(|slot| slot.generation.get() == generation);
        if !known {
            bump(&self.stray);
            return None;
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "`known`: the index names a slot, and a table has fewer than 2^32"
        )]
        let index = index as u32;
        self.arrive(index, status).then_some(index)
    }

    /// Puts an arrived slot at the back of the done queue. The queue is threaded through the
    /// slots, so it holds at most `N` and cannot be full.
    #[inline]
    pub(super) fn link(&self, index: u32) {
        self.slots[index as usize].next.set(NIL);
        match self.done_tail.replace(index) {
            NIL => self.done_head.set(index),
            tail => self.slots[tail as usize].next.set(index),
        }
    }

    #[inline]
    pub(super) fn has_done(&self) -> bool {
        self.done_head.get() != NIL
    }

    #[inline]
    pub(super) fn pop_done(&self) -> Option<u32> {
        let index = self.done_head.get();
        if index == NIL {
            return None;
        }
        let next = self.slots[index as usize].next.get();
        self.done_head.set(next);
        if next == NIL {
            self.done_tail.set(NIL);
        }
        Some(index)
    }

    #[inline]
    fn release(&self, slot: &Slot<T, S>) -> T {
        slot.state.set(FREE);
        slot.generation
            .set(slot.generation.get().wrapping_add(1) & Self::GENERATIONS);
        slot.next.set(self.free.replace(slot.index));
        // SAFETY: the slot held a value (it was out or done) and is now free, so this is the
        // one read of it.
        let held = unsafe { &*slot.lent.get() };
        // SAFETY: as above: the value is there, and is read this once.
        unsafe { held.assume_init_read() }
    }

    /// Ends the lease of an arrived slot: the value and its status, to the consumer.
    #[inline]
    pub(super) fn redeem(&self, index: u32) -> (T, S) {
        let slot = &self.slots[index as usize];
        debug_assert_eq!(slot.state.get(), DONE);
        bump(&self.returned);
        // SAFETY: the slot is done, and `arrive` wrote its status when it made it so.
        let status = unsafe { slot.status.get().assume_init() };
        (self.release(slot), status)
    }

    /// Ends the lease of an arrived slot that no handler may be given (a poisoned owner):
    /// the value and its status, to the owner, counted abandoned.
    pub(super) fn discard(&self, index: u32) -> (T, S) {
        let slot = &self.slots[index as usize];
        bump(&self.abandoned);
        // SAFETY: as `redeem`'s.
        let status = unsafe { slot.status.get().assume_init() };
        (self.release(slot), status)
    }

    /// Ends the lease of a slot whose submit the library refused. `None` when the slot is no
    /// longer out (the library ran its callback and refused as well).
    #[inline]
    pub(super) fn take_back(&self, index: u32) -> Option<T> {
        let slot = &self.slots[index as usize];
        if slot.state.get() != OUT {
            return None;
        }
        self.out.set(self.out.get() - 1);
        bump(&self.refused_back);
        Some(self.release(slot))
    }

    /// Ends every lease that is left, giving each value to `each` once, with its status where
    /// it had arrived: what the device never gave back, and what arrived and was not
    /// delivered.
    pub(super) fn sweep(&self, mut each: impl FnMut(T, Option<S>)) {
        while self.pop_done().is_some() {}
        for slot in &self.slots {
            let status = match slot.state.get() {
                FREE => continue,
                OUT => {
                    self.out.set(self.out.get() - 1);
                    None
                }
                // SAFETY: the slot is done, and `arrive` wrote its status.
                _ => Some(unsafe { slot.status.get().assume_init() }),
            };
            bump(&self.abandoned);
            each(self.release(slot), status);
        }
    }

    pub(super) fn poison(&self, payload: Box<dyn Any + Send>) {
        self.poisoned.set(true);
        // The first panic is the one kept.
        let first = self.panic.take().unwrap_or(payload);
        self.panic.set(Some(first));
    }

    pub(super) fn take_panic(&self) -> Option<Box<dyn Any + Send>> {
        self.panic.take()
    }

    pub(super) fn ledger(&self) -> Ledger {
        Ledger {
            lent: self.lent_n.get(),
            returned: self.returned.get(),
            refused_back: self.refused_back.get(),
            abandoned: self.abandoned.get(),
            stray: self.stray.get(),
            undeclared: self.undeclared.get(),
            refused_drops: self.refused_drops.get(),
            out: self.out.get(),
        }
    }
}

/// The storage of an owner's leases: `N` slots of `T`, and a completion record `S` beside
/// each.
///
/// It is made before the owner, which borrows it exclusively for as long as it lives, and is
/// read again ([`ledger`](Self::ledger)) once the owner is gone. The slots are allocated
/// once, here; nothing is allocated for a lease. A table that held a handler's panic stays
/// poisoned until [`take_panic`](Self::take_panic) is called.
///
/// A lent value whose own drop panics, where the table drops it (a poisoned owner discards
/// what arrives), unwinds into the library's call of the trampoline: the process aborts.
/// It is never undefined behaviour, and a `T` whose drop cannot panic never meets it.
///
/// **The slots outlive whatever the library still holds.** A context the library carries is
/// a slot's address, so the slots must live until the library's object is gone. An owner's
/// end sees to that. Where an owner never ended (it was forgotten with `mem::forget`, or its
/// end was refused), dropping this value frees nothing: the slots and every value still lent
/// are leaked, because the library may yet complete into them and its device may yet write
/// what was lent. A new owner made on this storage after that is given fresh slots.
pub struct Leases<T, const N: usize, S: Copy = Status> {
    /// The slots, in a box this value owns and frees unless an owner of it never ended. Kept
    /// as a pointer: the library's contexts point into the allocation, and a `Box` field
    /// would claim it exclusively each time this value moved.
    table: NonNull<Table<T, S, N>>,
    owns: PhantomData<Table<T, S, N>>,
}

impl<T, S: Copy, const N: usize> Leases<T, N, S> {
    /// An empty table: the one allocation of its life.
    ///
    /// # Panics
    ///
    /// Where `N` is 0.
    #[must_use]
    pub fn new() -> Self {
        Self {
            table: NonNull::from(Box::leak(Box::new(Table::new()))),
            owns: PhantomData,
        }
    }

    pub(super) fn table(&self) -> &Table<T, S, N> {
        // SAFETY: the allocation is live until this value's drop frees it, and it is only
        // ever reached by shared reference.
        unsafe { self.table.as_ref() }
    }

    /// The slots an owner takes. A table moves into its owner's door, so no other owner has
    /// held it: one that never ended is forgotten with its table.
    pub(super) fn take(&mut self) -> &Table<T, S, N> {
        let table = self.table();
        debug_assert!(!table.held.get(), "a table moves into one owner");
        table.held.set(true);
        table.depth.set(0);
        table.in_handler.set(false);
        table.handler.set(core::ptr::null_mut());
        table.handle.set(core::ptr::null_mut());
        table.pin();
        table
    }

    /// What became of every lease.
    #[must_use]
    pub fn ledger(&self) -> Ledger {
        self.table().ledger()
    }

    /// A handler's panic that was contained and never resurfaced (the owner was dropped
    /// first). Taking it makes the table usable again.
    pub fn take_panic(&mut self) -> Option<Box<dyn Any + Send>> {
        self.table().poisoned.set(false);
        self.table().take_panic()
    }
}

impl<T, S: Copy, const N: usize> Default for Leases<T, N, S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, S: Copy, const N: usize> core::fmt::Debug for Leases<T, N, S> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Leases")
            .field("capacity", &N)
            .field("ledger", &self.ledger())
            .finish()
    }
}

impl<T, const N: usize, S: Copy> Drop for Leases<T, N, S> {
    fn drop(&mut self) {
        if self.table().held.get() {
            // An owner took the slots and never ended: its library may still complete into
            // them, and its device may still write what was lent. Both are leaked.
            return;
        }
        self.table().sweep(|lent, _| drop(lent));
        // SAFETY: the allocation `new` leaked, freed this once; no owner holds it.
        drop(unsafe { Box::from_raw(self.table.as_ptr()) });
    }
}
