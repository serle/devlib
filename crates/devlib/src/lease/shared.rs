//! The lease table for a library that completes on a thread of its own: [`SharedLeases`],
//! the consumer's [`SharedDoor`], and what the trampolines call on the library's thread.
//!
//! One thread, the consumer's, starts leases; any thread of the library's ends them. A slot's
//! state is one atomic byte: the thread that moves it owns the slot's value from then on, so
//! the value itself needs no lock. Slots the library's threads are done with go onto a stack
//! they push with compare-and-swap and the consumer takes whole, which is the form of a
//! lock-free stack that has no ABA hazard; completions waiting for a polled consumer go onto
//! a second stack of the same kind. Both are threaded through the slots, so neither can be
//! full. The interleavings are model-checked with loom (`tests/loom`).

use core::any::Any;
use core::ffi::c_void;
use core::mem::{MaybeUninit, offset_of};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

#[cfg(loom)]
use loom::{
    cell::UnsafeCell,
    sync::Mutex,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU32, AtomicU64, Ordering},
};
#[cfg(not(loom))]
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU32, AtomicU64, Ordering},
};

use super::delivery::SubmitError;
use super::door::Lease;
use super::ledger::{Ledger, Status};

/// A cell whose accesses loom can watch: `core`'s, with loom's two methods.
#[cfg(not(loom))]
struct UnsafeCell<V>(core::cell::UnsafeCell<V>);

#[cfg(not(loom))]
impl<V> UnsafeCell<V> {
    const fn new(value: V) -> Self {
        Self(core::cell::UnsafeCell::new(value))
    }
    #[inline(always)]
    fn with<R>(&self, f: impl FnOnce(*const V) -> R) -> R {
        f(self.0.get())
    }
    #[inline(always)]
    fn with_mut<R>(&self, f: impl FnOnce(*mut V) -> R) -> R {
        f(self.0.get())
    }
}

const NIL: u32 = u32::MAX;
const FREE: u8 = 0;
/// With the device: the library's thread may end it.
const OUT: u8 = 1;
/// Ended by a thread of the library's, which owns the value until it hands it on.
const DONE: u8 = 2;

#[repr(C)]
struct Slot<T, S> {
    index: u32,
    state: AtomicU8,
    /// The next slot of whichever chain the slot is on: a stack, or the consumer's own lists.
    next: AtomicU32,
    status: UnsafeCell<MaybeUninit<S>>,
    lent: UnsafeCell<MaybeUninit<T>>,
}

/// The storage of a concurrent owner's leases: `N` slots of `T`, shared with the library's
/// threads.
///
/// It is `'static`, because the library may complete a lease after the owner is gone: a
/// `static`, or a leaked box. One owner uses a table for the life of the process.
pub struct SharedLeases<T, const N: usize, S: Copy = Status> {
    /// Slots the library's threads have freed, for the consumer to take whole.
    released: AtomicU32,
    /// Completions waiting for a polled consumer, newest first.
    done: AtomicU32,
    out: AtomicU32,
    claimed: AtomicBool,
    poisoned: AtomicBool,
    /// The handler, `*const H`, type-erased: set once, before the first lease.
    handler: AtomicPtr<()>,
    panic: Mutex<Option<Box<dyn Any + Send>>>,
    lent_n: AtomicU64,
    returned: AtomicU64,
    refused_back: AtomicU64,
    abandoned: AtomicU64,
    stray: AtomicU64,
    slots: [Slot<T, S>; N],
}

// SAFETY: a slot's value is reached only by the thread that last moved the slot's state, and
// everything else is atomics and a mutex. Values cross to the library's threads, so `T: Send`
// and `S: Send`.
unsafe impl<T: Send, S: Copy + Send, const N: usize> Sync for SharedLeases<T, N, S> {}
// SAFETY: as above.
unsafe impl<T: Send, S: Copy + Send, const N: usize> Send for SharedLeases<T, N, S> {}

#[inline(always)]
fn bump(c: &AtomicU64) {
    if Ledger::COUNTED {
        c.fetch_add(1, Ordering::Relaxed);
    }
}

impl<T, S: Copy, const N: usize> SharedLeases<T, N, S> {
    /// An empty table.
    ///
    /// # Panics
    ///
    /// Where `N` is 0.
    #[must_use]
    pub fn new() -> Self {
        assert!(
            N > 0 && N < NIL as usize,
            "a lease table holds between 1 and u32::MAX - 1 leases"
        );
        let mut index = 0_u32;
        Self {
            released: AtomicU32::new(NIL),
            done: AtomicU32::new(NIL),
            out: AtomicU32::new(0),
            claimed: AtomicBool::new(false),
            poisoned: AtomicBool::new(false),
            handler: AtomicPtr::new(core::ptr::null_mut()),
            panic: Mutex::new(None),
            lent_n: AtomicU64::new(0),
            returned: AtomicU64::new(0),
            refused_back: AtomicU64::new(0),
            abandoned: AtomicU64::new(0),
            stray: AtomicU64::new(0),
            slots: core::array::from_fn(|_| {
                let at = index;
                index += 1;
                Slot {
                    index: at,
                    state: AtomicU8::new(FREE),
                    next: AtomicU32::new(if at as usize + 1 == N { NIL } else { at + 1 }),
                    status: UnsafeCell::new(MaybeUninit::uninit()),
                    lent: UnsafeCell::new(MaybeUninit::uninit()),
                }
            }),
        }
    }

    /// What became of every lease so far. Read while the library's threads run, the counts
    /// are each exact and not one moment's.
    #[must_use]
    pub fn ledger(&self) -> Ledger {
        Ledger {
            lent: self.lent_n.load(Ordering::Relaxed),
            returned: self.returned.load(Ordering::Relaxed),
            refused_back: self.refused_back.load(Ordering::Relaxed),
            abandoned: self.abandoned.load(Ordering::Relaxed),
            stray: self.stray.load(Ordering::Relaxed),
            undeclared: 0,
            refused_drops: 0,
            out: self.out.load(Ordering::Relaxed),
        }
    }

    /// The table and the slot a context pointer names.
    ///
    /// # Safety
    ///
    /// `context` came from [`SharedDoor::context`] of a table of this type.
    #[inline]
    unsafe fn of_context<'a>(context: *mut c_void) -> (&'a Self, &'a Slot<T, S>) {
        let slot = context.cast_const().cast::<Slot<T, S>>();
        // SAFETY: by the contract, a slot of a table that lives for the process; `index` is
        // never written after `new`.
        let index = unsafe { (*slot).index };
        let at = offset_of!(Self, slots) + index as usize * size_of::<Slot<T, S>>();
        // SAFETY: the pointer has the whole table's provenance, so its start is in bounds.
        let table = unsafe { slot.cast::<u8>().sub(at) }.cast::<Self>();
        // SAFETY: the table lives for the process and is reached by shared reference only.
        let table = unsafe { &*table };
        (table, &table.slots[index as usize])
    }

    /// Pushes `slot` onto the stack at `head`. The caller owns the slot until the push lands.
    #[inline]
    fn push(&self, head: &AtomicU32, slot: &Slot<T, S>) {
        let mut top = head.load(Ordering::Relaxed);
        loop {
            slot.next.store(top, Ordering::Relaxed);
            // Release: the taker's Acquire swap sees the slot's `next`, state and value.
            match head.compare_exchange_weak(top, slot.index, Ordering::Release, Ordering::Relaxed)
            {
                Ok(_) => return,
                Err(now) => top = now,
            }
        }
    }

    /// Ends the lease of `slot` on the library's thread: the value, if this call is the one
    /// that ends it. `None`, counted `stray`, for a slot that is not out.
    #[inline]
    fn end(&self, slot: &Slot<T, S>) -> Option<T> {
        // Acquire: the consumer's Release store of OUT carries the value it wrote.
        if slot
            .state
            .compare_exchange(OUT, DONE, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            bump(&self.stray);
            return None;
        }
        self.out.fetch_sub(1, Ordering::Relaxed);
        // SAFETY: this thread moved the slot to DONE, so it alone reads the value, once.
        Some(slot.lent.with(|lent| unsafe { lent.cast::<T>().read() }))
    }

    fn poison(&self, payload: Box<dyn Any + Send>) {
        let mut kept = self
            .panic
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // The first panic is the one kept.
        kept.get_or_insert(payload);
        drop(kept);
        self.poisoned.store(true, Ordering::Release);
    }
}

impl<T, S: Copy, const N: usize> Default for SharedLeases<T, N, S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, S: Copy, const N: usize> core::fmt::Debug for SharedLeases<T, N, S> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SharedLeases")
            .field("capacity", &N)
            .field("ledger", &self.ledger())
            .finish()
    }
}

/// The body of a concurrent owner's trampoline, on the library's thread: the lease `context`
/// names has ended, and the owner's handler is given it here.
///
/// A panic in the handler is kept and poisons the table: it is resumed on the consumer's
/// thread at its next call on the owner, and no handler runs afterwards.
///
/// # Safety
///
/// `context` is the context a submit of a [`SharedDoor`] of these types gave the library, and
/// the door was made with a handler of type `H`.
pub unsafe fn arrived_concurrent<H, T, S: Copy, const N: usize>(context: *mut c_void, status: S)
where
    H: Fn(T, S) + Sync,
{
    // SAFETY: by this function's contract.
    let (table, slot) = unsafe { SharedLeases::<T, N, S>::of_context(context) };
    // Acquire: pairs with the Release of the door that set it, or took it away.
    let handler = table.handler.load(Ordering::Acquire);
    if handler.is_null() {
        // The owner became a polled one with this lease out: it waits for the consumer.
        // SAFETY: by this function's contract, which is that one's too.
        unsafe { queued_concurrent::<T, S, N>(context, status) };
        return;
    }
    let Some(lent) = table.end(slot) else { return };
    // The slot is free again before the handler runs: a handler that blocks holds no slot.
    slot.state.store(FREE, Ordering::Release);
    table.push(&table.released, slot);
    if table.poisoned.load(Ordering::Acquire) {
        bump(&table.abandoned);
        drop(lent);
        return;
    }
    bump(&table.returned);
    // SAFETY: the door stored a `&'static H` before its first lease, by the contract.
    let handler = unsafe { &*handler.cast::<H>() };
    if let Err(payload) = catch_unwind(AssertUnwindSafe(|| handler(lent, status))) {
        table.poison(payload);
    }
}

/// The body of a polled owner's trampoline over a concurrent library: the lease ends and
/// waits for the consumer's thread to take it. No code of the consumer's runs here.
///
/// # Safety
///
/// `context` is the context a submit of a [`SharedDoor`] of these types gave the library.
pub unsafe fn queued_concurrent<T, S: Copy, const N: usize>(context: *mut c_void, status: S) {
    // SAFETY: by this function's contract.
    let (table, slot) = unsafe { SharedLeases::<T, N, S>::of_context(context) };
    // Acquire: as `end`'s.
    if slot
        .state
        .compare_exchange(OUT, DONE, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        bump(&table.stray);
        return;
    }
    table.out.fetch_sub(1, Ordering::Relaxed);
    // SAFETY: this thread moved the slot to DONE, so it alone writes the status.
    slot.status.with_mut(|at| unsafe { (*at).write(status) });
    table.push(&table.done, slot);
}

/// The consumer's side of a [`SharedLeases`]: what a concurrent owner holds and forwards to.
///
/// One thread at a time uses it (`&mut self`); it may move between threads.
pub struct SharedDoor<T: 'static, const N: usize, S: Copy + 'static = Status> {
    table: &'static SharedLeases<T, N, S>,
    /// The consumer's own free slots.
    free: u32,
    /// The consumer's own waiting completions, oldest first.
    ready: u32,
}

impl<T, S: Copy, const N: usize> core::fmt::Debug for SharedDoor<T, N, S> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SharedDoor")
            .field("ledger", &self.ledger())
            .finish()
    }
}

impl<T, S: Copy, const N: usize> SharedDoor<T, N, S> {
    /// Takes the table for an owner whose handler runs on the library's threads. `None` where
    /// the table has an owner already, now or earlier: the library may still hold contexts
    /// of that one's leases.
    ///
    /// What is lent crosses to the library's threads, whatever the owner built on this door
    /// says of itself: hence `T: Send`.
    pub fn new<H>(table: &'static SharedLeases<T, N, S>, handler: &'static H) -> Option<Self>
    where
        T: Send,
        S: Send,
        H: Fn(T, S) + Sync,
    {
        let door = Self::polled(table)?;
        table.handler.store(
            core::ptr::from_ref(handler).cast_mut().cast(),
            Ordering::Release,
        );
        Some(door)
    }

    /// Takes the table for an owner whose completions the consumer takes with
    /// [`next`](Self::next). `None` as [`new`](Self::new).
    pub fn polled(table: &'static SharedLeases<T, N, S>) -> Option<Self>
    where
        T: Send,
        S: Send,
    {
        if table.claimed.swap(true, Ordering::AcqRel) {
            return None;
        }
        Some(Self {
            table,
            free: 0,
            ready: NIL,
        })
    }

    /// How many leases are with the device.
    #[must_use]
    pub fn outstanding(&self) -> u32 {
        self.table.out.load(Ordering::Relaxed)
    }

    /// Makes the door a polled one: from here no handler runs, and a lease that ends, one
    /// that is out now included, waits for [`next`](Self::next). A handler a thread of the
    /// library's has already entered runs to its end.
    pub fn stop_handler(&mut self) {
        self.table
            .handler
            .store(core::ptr::null_mut(), Ordering::Release);
    }

    /// Takes back every lease that is out, each value given to `each`: the leases the
    /// library will never end. They are counted `abandoned`.
    ///
    /// # Safety
    ///
    /// The library ends none of the leases that are out now, and uses nothing they lent:
    /// what it was to call for them is destroyed, or it has said it will not. A context that
    /// arrived afterwards would name a slot lent anew, and end that lease.
    pub unsafe fn sweep(&mut self, mut each: impl FnMut(T)) {
        for slot in &self.table.slots {
            // Whoever moves the slot out of OUT owns the value: a late thread loses.
            if slot
                .state
                .compare_exchange(OUT, FREE, Ordering::AcqRel, Ordering::Relaxed)
                .is_err()
            {
                continue;
            }
            self.table.out.fetch_sub(1, Ordering::Relaxed);
            bump(&self.table.abandoned);
            // SAFETY: this thread moved the slot out of OUT, so it alone reads the value, once.
            let lent = slot.lent.with(|at| unsafe { at.cast::<T>().read() });
            slot.next.store(self.free, Ordering::Relaxed);
            self.free = slot.index;
            each(lent);
        }
    }

    /// What became of every lease so far.
    #[must_use]
    pub fn ledger(&self) -> Ledger {
        self.table.ledger()
    }

    /// Resumes, on this thread, a panic a handler raised on the library's.
    ///
    /// # Panics
    ///
    /// With that panic, once.
    pub fn resurface(&mut self) {
        if self.table.poisoned.load(Ordering::Acquire) {
            let payload = self
                .table
                .panic
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            if let Some(payload) = payload {
                resume_unwind(payload);
            }
        }
    }

    fn slot(&self, index: u32) -> &'static Slot<T, S> {
        &self.table.slots[index as usize]
    }

    /// Starts a lease: `lent` is the device's from here. The library is then called with the
    /// lease's [`context`](Self::context), and what it answered is given to
    /// [`settle`](Self::settle).
    ///
    /// # Errors
    ///
    /// [`SubmitError::Full`] where every slot is taken, [`SubmitError::Poisoned`] after a
    /// handler's panic; each hands `lent` back.
    pub fn lend(&mut self, lent: T) -> Result<Lease, SubmitError<T>> {
        if self.table.poisoned.load(Ordering::Acquire) {
            return Err(SubmitError::Poisoned(lent));
        }
        if self.free == NIL {
            // Acquire: the pushers' Release publishes each slot's `next` and its FREE state.
            self.free = self.table.released.swap(NIL, Ordering::Acquire);
            if self.free == NIL {
                return Err(SubmitError::Full(lent));
            }
        }
        let slot = self.slot(self.free);
        self.free = slot.next.load(Ordering::Relaxed);
        // SAFETY: the slot is free and on the consumer's own list, so no thread reads it.
        slot.lent.with_mut(|at| unsafe { (*at).write(lent) });
        self.table.out.fetch_add(1, Ordering::Relaxed);
        bump(&self.table.lent_n);
        // Release: the library's thread that ends the lease sees the value.
        slot.state.store(OUT, Ordering::Release);
        Ok(Lease::of(slot.index))
    }

    /// The context pointer of a started lease: the slot's address, valid for the process.
    #[must_use]
    pub fn context(&self, lease: &Lease) -> *mut c_void {
        let at = offset_of!(SharedLeases<T, N, S>, slots)
            + lease.index() as usize * size_of::<Slot<T, S>>();
        // SAFETY: inside the table.
        unsafe { core::ptr::from_ref(self.table).cast::<u8>().add(at) }
            .cast_mut()
            .cast()
    }

    /// Judges a submit: `code` is what the library answered, 0 for taken.
    ///
    /// # Errors
    ///
    /// For any other code, [`SubmitError::Refused`] with the value handed back. Where a
    /// thread of the library's ended the lease all the same, [`SubmitError::Spent`].
    pub fn settle(&mut self, lease: Lease, code: i32) -> Result<(), SubmitError<T>> {
        if code == 0 {
            return Ok(());
        }
        let slot = self.slot(lease.index());
        // Whoever moves the slot out of OUT owns the value: this thread, or the library's.
        if slot
            .state
            .compare_exchange(OUT, FREE, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            return Err(SubmitError::Spent { code });
        }
        self.table.out.fetch_sub(1, Ordering::Relaxed);
        bump(&self.table.refused_back);
        // SAFETY: this thread moved the slot out of OUT, so it alone reads the value, once.
        let lent = slot.lent.with(|at| unsafe { at.cast::<T>().read() });
        slot.next.store(self.free, Ordering::Relaxed);
        self.free = slot.index;
        Err(SubmitError::Refused { code, lent })
    }

    /// The oldest completion not yet taken, for a polled owner: the value and its status.
    /// Completions of one thread of the library's come in the order they ended.
    #[expect(
        clippy::should_implement_trait,
        reason = "a door is no iterator: completions keep arriving"
    )]
    pub fn next(&mut self) -> Option<(T, S)> {
        if self.ready == NIL {
            // Acquire: the pushers' Release publishes each slot's `next`, value and status.
            let mut newest = self.table.done.swap(NIL, Ordering::Acquire);
            // The stack is newest first: turn it over.
            while newest != NIL {
                let slot = self.slot(newest);
                let older = slot.next.load(Ordering::Relaxed);
                slot.next.store(self.ready, Ordering::Relaxed);
                self.ready = newest;
                newest = older;
            }
        }
        if self.ready == NIL {
            return None;
        }
        let slot = self.slot(self.ready);
        self.ready = slot.next.load(Ordering::Relaxed);
        // SAFETY: the slot came off the done stack, so its lease has ended and the library's
        // thread has let go of it: this thread alone reads the value and the status, once.
        let lent = slot.lent.with(|at| unsafe { at.cast::<T>().read() });
        // SAFETY: as above; the thread that ended the lease wrote the status before pushing.
        let status = slot.status.with(|at| unsafe { at.cast::<S>().read() });
        slot.state.store(FREE, Ordering::Relaxed);
        slot.next.store(self.free, Ordering::Relaxed);
        self.free = slot.index;
        bump(&self.table.returned);
        Some((lent, status))
    }
}
