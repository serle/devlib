//! What an owner holds of its lease table, and what its trampolines call: [`Door`],
//! [`Inside`], [`Delivers`], [`arrived`] and [`queued`].
//!
//! The rules these keep, each once for every family:
//!
//! - a lease exists before the library is called, and a refusal hands the value back;
//! - a completion redeems its lease exactly once, and a second one touches nothing;
//! - a handler is never re-entered: what arrives while one runs waits in the slots;
//! - a handler's panic stops at the trampoline, poisons the owner, and is resumed from the
//!   dispatch call once the library has returned;
//! - a callback outside every declared dispatch point is counted, kept, and fails a checked
//!   build at the next one.

use core::ffi::c_void;
use core::marker::PhantomData;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use worldports::Booked;

use super::delivery::SubmitError;
use super::ledger::{Ledger, Status};
use super::table::{Leases, Table};

/// How one owner hands an arrived lease to its handler.
///
/// Implemented on a marker type of the owner's, which names the handler's type and builds what the handler is given beside the
/// value (the owner's `Within`).
pub trait Delivers<T, S: Copy, const N: usize> {
    /// The handler: the consumer's closure or function.
    type Handler;
    /// Hands `lent` and `status` to `handler`. `inside` is what a callback may still do with
    /// the owner's leases.
    fn deliver(handler: &mut Self::Handler, lent: T, status: S, inside: &Inside<'_, T, N, S>);
}

/// A lease that has been started and whose submit has not been judged yet.
#[derive(Debug)]
#[must_use = "a lease is settled with what the library answered"]
pub struct Lease(u32);

impl Lease {
    pub(super) const fn of(index: u32) -> Self {
        Self(index)
    }
    pub(super) const fn index(&self) -> u32 {
        self.0
    }

    /// Which of the table's `N` slots holds the lease: for an owner that keeps a word of
    /// its own beside each lease, in an array of its own.
    #[must_use]
    pub const fn slot(&self) -> usize {
        self.0 as usize
    }
}

/// What a callback may do with its owner's leases: lend again, and count. It is not the
/// owner: it cannot dispatch, end the owner, or be kept.
pub struct Inside<'a, T, const N: usize, S: Copy = Status> {
    table: &'a Table<T, S, N>,
}

impl<T, S: Copy, const N: usize> Clone for Inside<'_, T, N, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T, S: Copy, const N: usize> Copy for Inside<'_, T, N, S> {}

impl<T, S: Copy, const N: usize> core::fmt::Debug for Inside<'_, T, N, S> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Inside")
            .field("out", &self.table.out())
            .finish()
    }
}

impl<T, S: Copy, const N: usize> Inside<'_, T, N, S> {
    /// How many leases are with the device.
    #[must_use]
    pub fn outstanding(&self) -> u32 {
        self.table.out()
    }

    /// The word the owner keeps for its callbacks ([`Door::set_handle`]): the library's
    /// object.
    #[must_use]
    pub fn handle(&self) -> *mut () {
        self.table.handle.get()
    }

    /// Starts a lease from inside a callback: as [`Door::lend`].
    ///
    /// # Errors
    ///
    /// As [`Door::lend`]'s.
    #[inline]
    pub fn lend(&self, lent: T) -> Result<Lease, SubmitError<T>> {
        lend(self.table, lent)
    }

    /// The context pointer of a started lease: as [`Door::context`].
    #[must_use]
    #[inline]
    pub fn context(&self, lease: &Lease) -> *mut c_void {
        self.table.context(lease.0)
    }

    /// Judges a submit made from inside a callback: as [`Door::settle`].
    ///
    /// # Errors
    ///
    /// As [`Door::settle`]'s.
    #[inline]
    pub fn settle(&self, lease: Lease, code: i32) -> Result<(), SubmitError<T>> {
        settle(self.table, lease, code)
    }

    /// Starts a lease of a booked part from inside a callback: as [`Door::lend_booked`].
    ///
    /// # Errors
    ///
    /// As [`Door::lend_booked`]'s.
    #[inline]
    pub fn lend_booked(&self, lent: T) -> Result<Lease, SubmitError<T>>
    where
        T: Booked,
    {
        lend_booked(self.table, lent)
    }

    /// Judges a booked submit made from inside a callback: as [`Door::settle_booked`].
    ///
    /// # Errors
    ///
    /// As [`Door::settle_booked`]'s.
    #[inline]
    pub fn settle_booked(&self, lease: Lease, code: i32) -> Result<(), SubmitError<T>>
    where
        T: Booked,
    {
        settle_booked(self.table, lease, code)
    }
}

#[inline]
fn lend_booked<T: Booked, S: Copy, const N: usize>(
    table: &Table<T, S, N>,
    lent: T,
) -> Result<Lease, SubmitError<T>> {
    if table.poisoned.get() {
        return Err(SubmitError::Poisoned(lent));
    }
    let index = table
        .lend_marked(lent, Booked::mark_posted)
        .map_err(SubmitError::Full)?;
    // The submit that follows is a dispatch point, as `lend`'s.
    table.depth.set(table.depth.get() + 1);
    Ok(Lease(index))
}

#[inline]
fn settle_booked<T: Booked, S: Copy, const N: usize>(
    table: &Table<T, S, N>,
    lease: Lease,
    code: i32,
) -> Result<(), SubmitError<T>> {
    match settle(table, lease, code) {
        Err(SubmitError::Refused { code, mut lent }) => {
            lent.unpost();
            Err(SubmitError::Refused { code, lent })
        }
        other => other,
    }
}

#[inline]
fn lend<T, S: Copy, const N: usize>(
    table: &Table<T, S, N>,
    lent: T,
) -> Result<Lease, SubmitError<T>> {
    if table.poisoned.get() {
        return Err(SubmitError::Poisoned(lent));
    }
    let index = table.lend(lent).map_err(SubmitError::Full)?;
    // The submit that follows is a dispatch point: the library may complete inside it.
    table.depth.set(table.depth.get() + 1);
    Ok(Lease(index))
}

#[inline]
fn settle<T, S: Copy, const N: usize>(
    table: &Table<T, S, N>,
    lease: Lease,
    code: i32,
) -> Result<(), SubmitError<T>> {
    table.depth.set(table.depth.get() - 1);
    if code == 0 {
        return Ok(());
    }
    Err(match table.take_back(lease.0) {
        Some(lent) => SubmitError::Refused { code, lent },
        None => SubmitError::Spent { code },
    })
}

/// Hands one arrived lease to the handler. A panic in the handler stops here: it is kept in
/// the table and the owner is poisoned.
///
/// # Safety
///
/// `table.handler` points at a live `D::Handler` that nothing else is using, and `index` has
/// arrived.
#[inline(always)]
unsafe fn deliver_one<D, T, S: Copy, const N: usize>(table: &Table<T, S, N>, index: u32)
where
    D: Delivers<T, S, N>,
{
    if table.poisoned.get() {
        // No handler runs on a poisoned owner. The value is dropped, once.
        drop(table.discard(index));
        return;
    }
    let (lent, status) = table.redeem(index);
    // SAFETY: by this function's contract; `in_handler` keeps a nested arrival from making a
    // second exclusive reference.
    let handler = unsafe { &mut *table.handler.get().cast::<D::Handler>() };
    let inside = Inside { table };
    if let Err(payload) = catch_unwind(AssertUnwindSafe(|| {
        D::deliver(handler, lent, status, &inside)
    })) {
        table.poison(payload);
    }
}

/// Hands every queued arrival to the running dispatch point's handler, oldest first: what
/// arrived while a handler was running, or at a door with no handler.
///
/// # Safety
///
/// As [`deliver_one`]'s.
#[cold]
#[inline(never)]
unsafe fn drain<D, T, S: Copy, const N: usize>(table: &Table<T, S, N>)
where
    D: Delivers<T, S, N>,
{
    table.in_handler.set(true);
    while let Some(index) = table.pop_done() {
        // SAFETY: by this function's contract.
        unsafe { deliver_one::<D, T, S, N>(table, index) };
    }
    table.in_handler.set(false);
}

/// The body of an inline owner's trampoline: the lease `context` names has ended.
///
/// The handler of the running dispatch point is given it, here; where none can run
/// (a handler is already running, no dispatch point is open) it waits in its slot.
///
/// # Safety
///
/// `context` is the context a submit of a table of these types gave the library, the table is
/// still borrowed by its owner, and this is the owner's thread. Every dispatch point of the
/// owner that is running was entered with a `D::Handler`.
#[inline]
pub unsafe fn arrived<D, T, S: Copy, const N: usize>(context: *mut c_void, status: S)
where
    D: Delivers<T, S, N>,
{
    // SAFETY: by this function's contract.
    let (table, index) = unsafe { Table::<T, S, N>::of_context(context) };
    if !table.arrive(index, status) {
        return;
    }
    if table.depth.get() == 0 {
        // No declared dispatch point is running: the catalogue's list is wrong.
        table.undeclared.set(table.undeclared.get() + 1);
    }
    let ready = !table.handler.get().is_null() && !table.in_handler.get();
    if !ready || table.has_done() {
        // No handler to run (a drop, an undeclared door), one is running, or older arrivals
        // wait: queue it, so that delivery stays in arrival order.
        table.link(index);
        if ready {
            // SAFETY: a dispatch point set the handler and is not using it; none is running.
            unsafe { drain::<D, T, S, N>(table) };
        }
        return;
    }
    table.in_handler.set(true);
    // SAFETY: a dispatch point set the handler and is not using it; no handler is running.
    unsafe { deliver_one::<D, T, S, N>(table, index) };
    table.in_handler.set(false);
    if table.has_done() {
        // The handler submitted, and that submit completed something inline.
        // SAFETY: as above.
        unsafe { drain::<D, T, S, N>(table) };
    }
}

/// The body of a polled owner's trampoline (the adapter over a callback library): the lease
/// ends and waits in its slot. No code of the consumer's runs.
///
/// # Safety
///
/// `context` is the context a submit of a table of these types gave the library, the table is
/// still borrowed by its owner, and this is the owner's thread.
#[inline]
pub unsafe fn queued<T, S: Copy, const N: usize>(context: *mut c_void, status: S) {
    // SAFETY: by this function's contract.
    let (table, index) = unsafe { Table::<T, S, N>::of_context(context) };
    if table.arrive(index, status) {
        if table.depth.get() == 0 {
            table.undeclared.set(table.undeclared.get() + 1);
        }
        table.link(index);
    }
}

/// The owner's handle word, as [`Door::set_handle`] left it, from a context: for a trampoline
/// that must make a call of its owner's before or after the lease ends (free the library's
/// request, say).
///
/// # Safety
///
/// As [`queued`]'s.
#[inline]
#[must_use]
pub unsafe fn handle_of<T, S: Copy, const N: usize>(context: *mut c_void) -> *mut c_void {
    // SAFETY: by this function's contract.
    let (table, _) = unsafe { Table::<T, S, N>::of_context(context) };
    table.handle.get().cast()
}

/// Which of the table's `N` slots a context names, the index [`Lease::slot`] answered at the
/// submit: for a trampoline whose owner keeps a word beside each lease (the stamp a command was
/// submitted with, say).
///
/// # Safety
///
/// As [`queued`]'s.
#[inline]
#[must_use]
pub unsafe fn slot_of<T, S: Copy, const N: usize>(context: *mut c_void) -> usize {
    // SAFETY: by this function's contract.
    let (_, index) = unsafe { Table::<T, S, N>::of_context(context) };
    index as usize
}

/// Restores a table when a dispatch point ends, by return or by unwind: the depth it was
/// entered at, and no handler. A panic of the call itself (a handler's is contained before it
/// gets here) would otherwise leave the door open for the life of the table.
struct Running<'a, T, S: Copy, const N: usize> {
    table: &'a Table<T, S, N>,
    depth: u32,
}

impl<'a, T, S: Copy, const N: usize> Running<'a, T, S, N> {
    #[inline(always)]
    fn enter(table: &'a Table<T, S, N>, handler: *mut ()) -> Self {
        let depth = table.depth.get();
        table.depth.set(depth + 1);
        table.handler.set(handler);
        Self { table, depth }
    }
}

impl<T, S: Copy, const N: usize> Drop for Running<'_, T, S, N> {
    #[inline(always)]
    fn drop(&mut self) {
        self.table.handler.set(core::ptr::null_mut());
        self.table.depth.set(self.depth);
    }
}

/// An owner's side of its lease table.
///
/// The owner holds one, made from a [`Leases`] it then owns, and forwards to it: `lend` and
/// `settle` around each submit, `dispatch` around each call that may run callbacks, `end` in
/// its drop.
///
/// One thread uses a door: it is neither `Send` nor `Sync`.
pub struct Door<T, const N: usize, S: Copy = Status> {
    store: Leases<T, N, S>,
    one_thread: PhantomData<*mut ()>,
}

impl<T, S: Copy, const N: usize> core::fmt::Debug for Door<T, N, S> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Door")
            .field("ledger", &self.ledger())
            .finish()
    }
}

impl<T, S: Copy, const N: usize> Door<T, N, S> {
    /// Takes `store` for as long as the owner lives, and with it the owner's custody: the
    /// table is the owner's, so nothing outside it can drop the slots while the library may
    /// still complete into them. The table starts with no dispatch point running and no
    /// handler.
    ///
    /// Dropped with the owner, the slots are freed once the owner ended, and leaked with what
    /// is out where it never did.
    pub fn new(mut store: Leases<T, N, S>) -> Self {
        store.take();
        Self {
            store,
            one_thread: PhantomData,
        }
    }

    fn table(&self) -> &Table<T, S, N> {
        self.store.table()
    }

    /// Keeps a word of the owner's for its callbacks: the library's object, which
    /// [`Inside::handle`] answers.
    pub fn set_handle(&self, handle: *mut ()) {
        self.table().handle.set(handle);
    }

    /// How many leases are with the device.
    #[must_use]
    #[inline]
    pub fn outstanding(&self) -> u32 {
        self.table().out()
    }

    /// What became of every lease so far.
    #[must_use]
    pub fn ledger(&self) -> Ledger {
        self.table().ledger()
    }

    /// Whether a handler panicked: the owner takes no more work.
    #[must_use]
    pub fn is_poisoned(&self) -> bool {
        self.table().poisoned.get()
    }

    /// Whether a dispatch point of the owner is running.
    #[must_use]
    pub fn is_dispatching(&self) -> bool {
        self.table().depth.get() > 0
    }

    /// Starts a lease: `lent` is the device's from here. The library is then called with the
    /// lease's [`context`](Self::context) or [`key`](Self::key), and what it answered is
    /// given to [`settle`](Self::settle). The lease exists before the call, because a library
    /// may complete inside its own submit.
    ///
    /// # Errors
    ///
    /// [`SubmitError::Full`] where every slot is taken, [`SubmitError::Poisoned`] after a
    /// handler's panic; each hands `lent` back.
    #[inline]
    pub fn lend(&self, lent: T) -> Result<Lease, SubmitError<T>> {
        lend(self.table(), lent)
    }

    /// The context pointer of a started lease, for a library that carries a pointer: the
    /// slot's address. It is valid until the lease ends.
    #[must_use]
    #[inline]
    pub fn context(&self, lease: &Lease) -> *mut c_void {
        self.table().context(lease.0)
    }

    /// Starts a lease of a booked part ([`Booked`]): as [`lend`](Self::lend), and the part is
    /// marked posted once the table holds it, before the library is called. Judge the submit
    /// with [`settle_booked`](Self::settle_booked), which unmarks a part the library refused.
    ///
    /// # Errors
    ///
    /// As [`lend`](Self::lend): the part comes back unmarked.
    #[inline]
    pub fn lend_booked(&self, lent: T) -> Result<Lease, SubmitError<T>>
    where
        T: Booked,
    {
        lend_booked(self.table(), lent)
    }

    /// Judges the submit of a lease started with [`lend_booked`](Self::lend_booked): as
    /// [`settle`](Self::settle), and a part the library refused is unmarked before it is
    /// handed back.
    ///
    /// # Errors
    ///
    /// As [`settle`](Self::settle).
    #[inline]
    pub fn settle_booked(&self, lease: Lease, code: i32) -> Result<(), SubmitError<T>>
    where
        T: Booked,
    {
        settle_booked(self.table(), lease, code)
    }

    /// The key of a started lease, for a library that carries a number: the slot's index and
    /// its generation, so a key answered twice is refused the second time.
    #[must_use]
    #[inline]
    pub fn key(&self, lease: &Lease) -> u64 {
        self.table().key(lease.0)
    }

    /// Judges a submit: `code` is what the library answered, 0 for taken.
    ///
    /// # Errors
    ///
    /// For any other code, [`SubmitError::Refused`] with the value handed back: no completion
    /// comes. Where the library completed the lease and refused as well,
    /// [`SubmitError::Spent`]: the completion has the value.
    #[inline]
    pub fn settle(&self, lease: Lease, code: i32) -> Result<(), SubmitError<T>> {
        settle(self.table(), lease, code)
    }

    /// Test only: starts a lease as a row wrongly declared `dispatches: none` would, with no
    /// dispatch point around the library's call.
    #[cfg(feature = "fixtures")]
    #[doc(hidden)]
    pub fn lend_quietly(&self, lent: T) -> Result<Lease, SubmitError<T>> {
        let lease = lend(self.table(), lent)?;
        self.table().depth.set(self.table().depth.get() - 1);
        Ok(lease)
    }

    /// Test only: judges a submit started with `lend_quietly`.
    #[cfg(feature = "fixtures")]
    #[doc(hidden)]
    pub fn settle_quietly(&self, lease: Lease, code: i32) -> Result<(), SubmitError<T>> {
        self.table().depth.set(self.table().depth.get() + 1);
        settle(self.table(), lease, code)
    }

    /// Runs `call`, a call of a row that dispatches this owner, with `handler` as the handler
    /// of every completion that arrives inside it. A handler's panic is resumed from here,
    /// after `call` has returned.
    ///
    /// The owner's method that forwards here takes `&mut self` and `&mut H`: while it runs,
    /// safe code reaches the owner through nothing else.
    ///
    /// # Panics
    ///
    /// With a handler's own panic. In a build with debug assertions, where a callback of this
    /// owner arrived outside every dispatch point since the last one: the catalogue declares
    /// some row `dispatches: none` that is not. What arrived is delivered first.
    #[inline]
    #[track_caller]
    pub fn dispatch<D, R>(&mut self, handler: &mut D::Handler, call: impl FnOnce(&Self) -> R) -> R
    where
        D: Delivers<T, S, N>,
    {
        let table = self.table();
        let running = Running::enter(table, core::ptr::from_mut(handler).cast());
        let answer = call(self);
        if table.has_done() {
            // What arrived at an undeclared door before this dispatch point, delivered now.
            // SAFETY: the handler was set above from an exclusive borrow that `call` could
            // not use, and no handler is running.
            unsafe { drain::<D, T, S, N>(table) };
        }
        drop(running);
        if table.poisoned.get() {
            self.resurface();
        }
        if cfg!(debug_assertions) && table.undeclared.get() != table.undeclared_told.get() {
            self.undeclared("since its last dispatch point");
        }
        answer
    }

    #[cold]
    #[track_caller]
    fn undeclared(&self, place: &str) -> ! {
        let arrived = self.table().undeclared.get() - self.table().undeclared_told.get();
        self.table()
            .undeclared_told
            .set(self.table().undeclared.get());
        panic!(
            "{arrived} callback(s) of this owner arrived {place}: the row that ran them must \
             say `dispatches:` this owner"
        );
    }

    #[cold]
    fn resurface(&self) {
        if let Some(payload) = self.table().take_panic() {
            resume_unwind(payload);
        }
    }

    /// Runs `call`, a poll of a polled owner over a callback library: completions that
    /// arrive inside it wait in their slots.
    ///
    /// # Panics
    ///
    /// In a build with debug assertions, where a callback of this owner arrived outside
    /// every dispatch point since the last one, as [`dispatch`](Self::dispatch) does. What
    /// arrived is kept for [`next`](Self::next).
    #[inline]
    #[track_caller]
    pub fn turn<R>(&mut self, call: impl FnOnce(&Self) -> R) -> R {
        let running = Running::enter(self.table(), core::ptr::null_mut());
        let answer = call(self);
        drop(running);
        if cfg!(debug_assertions)
            && self.table().undeclared.get() != self.table().undeclared_told.get()
        {
            self.undeclared("since its last dispatch point");
        }
        answer
    }

    /// A completion a polled library handed back as data: the lease `key` names has ended
    /// with `status` and waits to be taken. False, and counted `stray`, for a key that names
    /// no lease that is out.
    #[inline]
    pub fn arrive_key(&self, key: u64, status: S) -> bool {
        match self.table().arrive_key(key, status) {
            Some(index) => {
                self.table().link(index);
                true
            }
            None => false,
        }
    }

    /// Ends the leases the device will never answer, as if it had: each lease that is out
    /// and whose slot `pick` chooses arrives with the status `status` makes from its key, and
    /// waits to be taken like any other. It answers how many.
    ///
    /// For a polled library whose objects can be destroyed with requests out (a queue pair
    /// of a completion queue that lives on): the owner picks that object's slots. A record
    /// of one of them that turns up afterwards is `stray`.
    pub fn flush(
        &self,
        mut pick: impl FnMut(usize) -> bool,
        mut status: impl FnMut(u64) -> S,
    ) -> u32 {
        let mut flushed = 0;
        for index in 0..N {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "a table has fewer than 2^32 slots"
            )]
            let slot = index as u32;
            if self.table().is_out(slot)
                && pick(index)
                && self.table().arrive(slot, status(self.table().key(slot)))
            {
                self.table().link(slot);
                flushed += 1;
            }
        }
        flushed
    }

    /// The oldest completion not yet taken: the value and its status.
    #[inline]
    #[expect(
        clippy::should_implement_trait,
        reason = "a door is no iterator: it is polled between takes"
    )]
    pub fn next(&mut self) -> Option<(T, S)> {
        self.table()
            .pop_done()
            .map(|index| self.table().redeem(index))
    }

    /// Ends the owner with its handler: `free` is the library's destroy, a dispatch point, so
    /// the leases the library ends inside it are delivered. It is given the door, for a
    /// destroy that must watch what is out. What is left afterwards (never answered) is given
    /// to `rest` with no status and counted abandoned. It answers the final ledger.
    ///
    /// # Panics
    ///
    /// With a handler's own panic, after everything is reclaimed. With `free`'s own: the
    /// owner then counts as never ended, and its storage keeps what is out. Where `free`
    /// called [`keep`](Self::keep), nothing is swept and the storage keeps what is out.
    pub fn close<D>(
        &mut self,
        handler: &mut D::Handler,
        free: impl FnOnce(&Self),
        rest: impl FnMut(T, Option<S>),
    ) -> Ledger
    where
        D: Delivers<T, S, N>,
    {
        let table = self.table();
        let running = Running::enter(table, core::ptr::from_mut(handler).cast());
        free(self);
        // SAFETY: the handler was set above from an exclusive borrow, and none is running.
        unsafe { drain::<D, T, S, N>(table) };
        drop(running);
        if !table.kept.get() {
            table.sweep(rest);
            table.held.set(false);
        }
        let ledger = table.ledger();
        if let Some(payload) = table.take_panic() {
            resume_unwind(payload);
        }
        ledger
    }

    /// Ends the owner with no handler, for its drop: `free` is the library's destroy, and
    /// every lease left afterwards, completed or not, is given to `rest` once and counted
    /// abandoned.
    ///
    /// It answers false, runs nothing and counts `refused_drops` where a dispatch point of
    /// the owner is running: safe code cannot get there, a raw copy of the owner can, and
    /// freeing the library's object under its own call is the fault this refuses.
    ///
    /// An owner that never gets a true answer here (it was forgotten, its end was refused,
    /// `free` panicked, `free` called [`keep`](Self::keep)) never ended: its storage then keeps
    /// the slots and what is out for good, since the library may still complete into them.
    pub fn end(&self, free: impl FnOnce(), rest: impl FnMut(T, Option<S>)) -> bool {
        let table = self.table();
        if table.depth.get() > 0 {
            table.refused_drops.set(table.refused_drops.get() + 1);
            return false;
        }
        let running = Running::enter(table, core::ptr::null_mut());
        free();
        drop(running);
        if table.kept.get() {
            return false;
        }
        table.sweep(rest);
        table.held.set(false);
        true
    }

    /// Says, from inside [`close`](Self::close)'s or [`end`](Self::end)'s `free`, that the
    /// library's object was not destroyed and may still complete into the slots: the end then
    /// sweeps nothing and leaves the table held, so the custody storage keeps the slots and
    /// what is out for good (the owner's drop leaks them), as for an owner that never ended.
    /// `close` answers the ledger with those leases still out; `end` answers false.
    pub fn keep(&self) {
        self.table().kept.set(true);
    }
}
