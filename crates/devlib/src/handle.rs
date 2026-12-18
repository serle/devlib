//! Entries a library hands out inside a handle, and the tables that hold them.
//!
//! A **slot** is a function pointer the library keeps in a structure it returned, where a C
//! program reaches it through a header's inline function: libibverbs keeps `post_send` in every
//! open context. No name finds it; it is read from the handle. A **table read from a handle**
//! (`#[devlib::table(.., per_handle(handle = ..))]`) holds the slots of one such handle, and
//! may hold beside them any entry that is found once for the process, so that one table has
//! everything a header's inline function calls.

use core::ffi::c_void;
use core::ptr;
use core::ptr::NonNull;
use core::sync::atomic::AtomicBool;

use worldports::{World, WorldCell};

use crate::catalogue::{Catalogued, Wanted};
use crate::table::{Entry, Table, resolve_into};
use crate::{LoadError, Requirement};

/// An entry found once for the process: an exported function or a global. `catalogue!`
/// implements it; a slot is not one.
///
/// # Safety
///
/// The entry's address is the one its library's loader answers for `COLUMNS.symbol`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is read from a handle the library returned, not found once for the process",
    label = "a slot: no table resolved for the whole process holds it",
    note = "put it in a table marked `per_handle(handle = ..)`, and read that table with the bound table's `resolve_for(handle)`"
)]
pub unsafe trait ProcessWide: Catalogued {}

/// An entry a table read from an `H` may hold: a slot of that handle, or any entry found once
/// for the process. `catalogue!` implements it.
///
/// # Safety
///
/// What `__read_for` answers is the entry's function for `handle`, of the type `Raw`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no entry of a table read from `{H}`",
    label = "a slot of another handle",
    note = "a table read from a handle holds that handle's slots, and entries found once for the process"
)]
pub unsafe trait ReadFor<H>: Catalogued {
    /// The entry for `handle`: a slot is read from it; any other entry is `found`, the address
    /// the loader answered. `None` where the handle, or the library, lacks the entry.
    ///
    /// # Safety
    ///
    /// `handle` is live and came from the entry's library; `found` is the loader's answer for
    /// this entry.
    unsafe fn __read_for(handle: H, found: Option<NonNull<c_void>>) -> Option<Self::Raw>;
}

/// The entry at the address the loader answered: what `ReadFor` is for an entry found once for
/// the process.
///
/// # Safety
///
/// `found` is the loader's answer for `E`.
#[doc(hidden)]
#[inline]
#[must_use]
pub unsafe fn process_wide<E: ProcessWide>(found: Option<NonNull<c_void>>) -> Option<E::Raw> {
    // SAFETY: the caller's contract, and `Catalogued`'s: the function at the address has the
    // type `E::Raw`.
    found.map(|addr| unsafe { E::Raw::from_addr(addr) })
}

/// A table read from a handle the library returned.
///
/// Its fields are that handle's slots, and entries found once for the process.
/// `#[devlib::table(.., per_handle(handle = ..))]` implements it, and a family's bound table
/// reads one with `resolve_for(handle)`.
///
/// The slots are read once, when the table is read: a library that changed a handle's slots
/// afterwards would not be followed. libibverbs' providers fill a context's slots while it is
/// opened, and not again.
///
/// # Safety
///
/// Every pointer the table hands out is the entry's own for the handle it was read from.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no table read from a handle",
    note = "mark the table `#[devlib::table(library = .., per_handle(handle = <the handle's type>))]`"
)]
pub unsafe trait HandleTable: Table + Sized {
    /// The handle, as C passes it (`*mut abi::ibv_context`).
    type Handle: Copy;

    /// Reads the table for `handle` in world `w`.
    ///
    /// # Errors
    ///
    /// The library's refusal; `NotOffered` naming the first required entry the handle or the
    /// library lacks; `NotYet` while another thread of `w` looks up the table's process-wide
    /// entries.
    ///
    /// # Safety
    ///
    /// `handle` is live, and came from the table's library in `w`.
    #[doc(hidden)]
    unsafe fn __read<W: World>(w: &W, handle: Self::Handle) -> Result<Self, LoadError>;
}

/// What the loader answered for each field of a table read from a handle, in the fields'
/// order: `None` for a slot, which no name finds, and for an entry the library lacks.
#[doc(hidden)]
#[derive(Debug)]
pub struct Found<const N: usize>([Option<NonNull<c_void>>; N]);

// SAFETY: the addresses are of functions and data of a loaded library, which any thread may
// hold; nothing is read through them here.
unsafe impl<const N: usize> Send for Found<N> {}
// SAFETY: as above.
unsafe impl<const N: usize> Sync for Found<N> {}

impl<const N: usize> Found<N> {
    /// The addresses, in the fields' order.
    #[must_use]
    pub fn addrs(&self) -> [Option<NonNull<c_void>>; N] {
        self.0
    }
}

/// What a field of a table read from a handle asks for: entry `E`, which that handle's table
/// may hold, required or not.
///
/// # Panics
///
/// At build time, when a required field names an entry its library may lack at any version,
/// or the entry's columns do not suit how its library resolves.
#[doc(hidden)]
#[must_use]
pub const fn wanted_for<T, E>(required: bool) -> Wanted
where
    T: HandleTable,
    E: Catalogued<Library = T::Library> + ReadFor<T::Handle>,
{
    Wanted::of::<T, E>(required)
}

/// Looks up the process-wide entries among a handle table's fields against the library's one
/// binding: every required one or none, and each optional one where the library has it.
///
/// # Errors
///
/// As `resolve_catalogued`.
#[doc(hidden)]
pub fn found<T: Table, W: World, const N: usize>(
    w: &W,
    rows: &'static [Requirement],
    fields: &[Wanted; N],
    resolved: &'static WorldCell<AtomicBool>,
) -> Result<Found<N>, LoadError> {
    let by_name = |f: &&Wanted| !f.columns().slot && !f.columns().per_device;
    let asked: Vec<&Wanted> = fields.iter().filter(by_name).collect();
    let since: Vec<_> = asked.iter().map(|f| f.columns().since).collect();
    let nodes: Vec<_> = asked.iter().map(|f| f.columns().node).collect();
    let entries: Vec<(&'static str, &[&'static str])> = asked
        .iter()
        .zip(&nodes)
        .map(|(f, node)| (f.columns().symbol, node.as_slice()))
        .collect();
    let required: Vec<bool> = asked.iter().map(|f| f.required()).collect();
    let mut addrs = vec![None; asked.len()];
    // SAFETY: no device: the entries resolve against the binding.
    unsafe {
        resolve_into::<T::Library, W>(w, None, rows, &since, &entries, &required, &mut addrs)
    }?;
    crate::rows::set_resolved(w, resolved);
    let mut all = [None; N];
    let mut looked_up = addrs.into_iter();
    for (field, addr) in fields.iter().zip(&mut all) {
        if by_name(&field) {
            *addr = looked_up.next().flatten();
        }
    }
    Ok(Found(all))
}

/// The handle as the per-device getter takes it: a pointer's address.
#[doc(hidden)]
pub trait DeviceWord: Copy {
    /// The handle as a `void *`.
    fn device_word(self) -> *mut c_void;
}

impl<T> DeviceWord for *mut T {
    fn device_word(self) -> *mut c_void {
        self.cast()
    }
}

impl<T> DeviceWord for *const T {
    fn device_word(self) -> *mut c_void {
        self.cast_mut().cast()
    }
}

impl DeviceWord for u64 {
    fn device_word(self) -> *mut c_void {
        // A handle that is a number is never a device the getter takes; a table over one holds
        // no per-device entry, so this is never asked.
        ptr::without_provenance_mut(usize::try_from(self).unwrap_or(usize::MAX))
    }
}

/// Asks the per-device getter for each of a handle table's fields that is a per-device entry,
/// for `device`, one world call each, and puts each answer in `addrs` at its field's place:
/// what the process-wide lookup left `None`. A table with no such field makes no call.
///
/// # Errors
///
/// `NotOffered` naming the first required entry the getter answers null for; the binding's
/// refusal.
///
/// # Safety
///
/// `device` is live, came from the table's library in `w`, and the per-device getter takes it.
#[doc(hidden)]
pub unsafe fn through_getter<T: Table, W: World, const N: usize>(
    w: &W,
    device: *mut c_void,
    rows: &'static [Requirement],
    fields: &[Wanted; N],
    mut addrs: [Option<NonNull<c_void>>; N],
) -> Result<[Option<NonNull<c_void>>; N], LoadError> {
    let asked: Vec<usize> = (0..N).filter(|&i| fields[i].columns().per_device).collect();
    if asked.is_empty() {
        return Ok(addrs);
    }
    let since = vec![None; asked.len()];
    let entries: Vec<(&'static str, &[&'static str])> = asked
        .iter()
        .map(|&i| (fields[i].columns().symbol, &[][..]))
        .collect();
    let required: Vec<bool> = asked.iter().map(|&i| fields[i].required()).collect();
    let mut found = vec![None; asked.len()];
    // SAFETY: this function's contract.
    unsafe {
        resolve_into::<T::Library, W>(
            w,
            Some(device),
            rows,
            &since,
            &entries,
            &required,
            &mut found,
        )
    }?;
    for (&i, addr) in asked.iter().zip(found) {
        addrs[i] = addr;
    }
    Ok(addrs)
}

/// The entry at the address the per-device getter answered: what `ReadFor` is for an entry
/// asked of it.
///
/// # Safety
///
/// `found` is the getter's answer for `E`.
#[doc(hidden)]
#[inline]
#[must_use]
pub unsafe fn asked_of_getter<E: Catalogued>(found: Option<NonNull<c_void>>) -> Option<E::Raw> {
    // SAFETY: the caller's contract, and `Catalogued`'s: the function at the address has the
    // type `E::Raw`.
    found.map(|addr| unsafe { E::Raw::from_addr(addr) })
}

#[cfg(test)]
mod tests {
    use core::ptr::NonNull;

    use super::Found;

    #[test]
    fn what_was_found_is_answered_in_the_fields_order() {
        let mut word = 0_u8;
        let addr = NonNull::from(&mut word).cast();
        let found = Found([None, Some(addr), None]);
        assert_eq!(found.addrs(), [None, Some(addr), None]);
    }
}
