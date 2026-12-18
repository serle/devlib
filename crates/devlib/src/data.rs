//! The entries of a catalogue that are no function: a library's **global** (a data symbol its
//! header's inline functions read, such as DPDK's `rte_eth_fp_ops`) and its **thread-local**
//! (one word per thread, such as DPDK's `per_lcore__rte_errno`).
//!
//! A global is held in a table like a function is, and read through [`Global`], a pointer that
//! is never turned into a reference. A thread-local is resolved on the thread that reads it,
//! into [`ThreadLocal`], a handle that cannot leave that thread.

use core::ffi::c_void;
use core::fmt;
use core::marker::PhantomData;
use core::ptr::NonNull;
use std::ffi::CString;

use worldports::World;

use crate::binding::sealed::Sealed;
use crate::catalogue::{Catalogued, Columns};
use crate::decl::Resolution;
use crate::dl::{self, Scope};
use crate::table::Entry;
use crate::{Library, LoadError};

/// A library's data symbol: the address of its first element, in memory the library owns.
///
/// It is a pointer and stays one. The library writes this memory while the program runs, so
/// nothing here hands out a reference to it: a read goes through a raw pointer, under the
/// library's own rule for when the memory is quiet.
pub struct Global<T>(NonNull<T>);

impl<T> Clone for Global<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Global<T> {}

impl<T> fmt::Debug for Global<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Global").field(&self.0).finish()
    }
}

// SAFETY: the pointer names data of a library that stays mapped for the life of the process
// and belongs to no thread; every read through it is the reader's own `unsafe`, under the
// library's contract, and nothing here writes through it.
unsafe impl<T> Send for Global<T> {}
// SAFETY: as above.
unsafe impl<T> Sync for Global<T> {}

impl<T> Entry for Global<T> {
    unsafe fn from_addr(addr: NonNull<c_void>) -> Self {
        Self(addr.cast())
    }
}

impl<T> Global<T> {
    /// The symbol's address: its first element.
    #[inline(always)]
    #[must_use]
    pub const fn as_ptr(self) -> NonNull<T> {
        self.0
    }

    /// Element `index` of a symbol that is an array.
    ///
    /// The symbol's length is the library's build option, which the loader does not answer, so
    /// nothing here checks the index.
    ///
    /// # Safety
    ///
    /// `index` is below the array's length: a number the library itself handed out, such as a
    /// port's.
    #[inline(always)]
    #[must_use]
    pub const unsafe fn element(self, index: usize) -> NonNull<T> {
        // SAFETY: the caller's contract: the element is inside the library's array.
        unsafe { self.0.add(index) }
    }
}

/// A catalogue entry that is a global: `catalogue!` implements it from a `globals:` row.
pub trait GlobalEntry: Catalogued<Raw = Global<<Self as GlobalEntry>::Item>> {
    /// The type of the symbol, or of one element where it is an array.
    type Item;
}

/// A catalogue entry that is one word per thread: `catalogue!` implements it from a
/// `thread_locals:` row, on an empty enum named as the C symbol.
///
/// What a world that simulates threads owes a word per thread is in [`ThreadLocal`]'s docs.
///
/// # Safety
///
/// The library defines `COLUMNS.symbol` (at `COLUMNS.node`, if it has one) as a thread-local
/// object of type `Item`, for which every bit pattern the library stores is a value.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a thread-local entry of a catalogue",
    note = "a thread-local is declared in its family's `devlib::catalogue!`, under `thread_locals:`"
)]
pub unsafe trait PerThread: Sized + 'static {
    /// The library the word is in.
    type Library: Library;
    /// The word's type.
    type Item: Copy;
    /// How the word is looked up.
    const COLUMNS: Columns;
}

/// The calling thread's copy of a library's thread-local word.
///
/// Resolved once per thread by the entry's `resolve(&world)`, which is one loader call; a read
/// is then one load. The handle is neither `Send` nor `Sync`: another thread has another word,
/// and resolves its own.
///
/// # In a simulated world
///
/// The handle holds the address the world's loader answered for the thread that asked, and
/// "thread" in the paragraph above is the operating system's. On a real machine that is the
/// whole rule. A world that runs simulated threads keeps the handle sound in one of two ways,
/// and says in its own documentation which:
///
/// - a simulated thread never moves to another OS thread while a `ThreadLocal` it resolved is
///   alive; or
/// - its loader answers a word per simulated thread, which stays that thread's wherever it
///   runs.
///
/// Under neither, a handle resolved on one OS thread reads another simulated thread's word
/// after a move: a wrong answer, and a data race where the two run at once. The error word of
/// a refused call needs no such rule: the generated method looks it up, writes it and lets it
/// go in one statement, on the thread the call was made on.
pub struct ThreadLocal<'w, T> {
    word: NonNull<T>,
    // The world the lookup went through, and a thread the handle cannot leave.
    _held: PhantomData<(&'w (), *mut ())>,
}

impl<T> fmt::Debug for ThreadLocal<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ThreadLocal").field(&self.word).finish()
    }
}

impl<'w, T: Copy> ThreadLocal<'w, T> {
    /// The calling thread's word of entry `E`, looked up through `w`'s loader.
    ///
    /// # Errors
    ///
    /// The library's refusal, or `NotOffered` naming the symbol where the library lacks it.
    #[doc(hidden)]
    pub fn __resolve<E, W>(w: &'w W) -> Result<Self, LoadError>
    where
        E: PerThread<Item = T>,
        W: World,
    {
        Ok(Self {
            word: thread_word::<E, W>(w)?,
            _held: PhantomData,
        })
    }

    /// The word's value now.
    #[inline(always)]
    #[must_use]
    pub fn read(&self) -> T {
        // SAFETY: the word is this thread's, in a library that stays mapped, and `PerThread`
        // vouches for its type; only this thread and the library's code on it touch it.
        unsafe { self.word.as_ptr().read() }
    }

    /// The word's address, for a caller that writes it as the library would.
    #[inline(always)]
    #[must_use]
    pub const fn as_ptr(&self) -> NonNull<T> {
        self.word
    }
}

/// The address of the calling thread's word of entry `E`: one lookup through `w`'s loader.
///
/// The address is not compared with the bound objects, as a function's is: a thread's words
/// lie in that thread's own block, outside every object.
///
/// # Errors
///
/// The library's refusal, or `NotOffered` naming the symbol.
pub(crate) fn thread_word<E: PerThread, W: World>(w: &W) -> Result<NonNull<E::Item>, LoadError> {
    let d = <E::Library as Sealed>::DECL;
    let missing = LoadError::NotOffered {
        library: d.name,
        symbol: Some(E::COLUMNS.symbol),
    };
    let binding = crate::binding::bind_or_join::<E::Library, W>(w)?;
    let l = w.loader();
    let symbol = CString::new(E::COLUMNS.symbol).map_err(|_| missing)?;
    let mut handles = binding.handles().iter();
    let found = match (d.resolve, E::COLUMNS.node) {
        (Some(Resolution::Dlsym), None) => handles.find_map(|&h| dl::sym(l, Scope::In(h), &symbol)),
        (Some(Resolution::Dlvsym), Some(node)) => {
            let node = CString::new(node).map_err(|_| missing)?;
            handles.find_map(|&h| dl::vsym(l, Scope::In(h), &symbol, &node))
        }
        // Refused when the catalogue is built (`check_thread_local`).
        _ => None,
    };
    found.map(NonNull::cast).ok_or(missing)
}

/// A thread-local's columns suit how its library resolves: by name, or by name and node. No
/// getter answers a thread's word.
///
/// # Panics
///
/// At build time, with the message the catalogue's author reads.
#[doc(hidden)]
pub const fn check_thread_local<E: PerThread>() {
    let columns = E::COLUMNS;
    assert!(
        columns.since.is_none() && !columns.optional,
        "a thread-local has neither `since` nor `optional`"
    );
    match <E::Library as Sealed>::DECL.resolve {
        Some(Resolution::Dlsym) => assert!(
            columns.node.is_none(),
            "a library resolved by name gives its thread-locals no `node`"
        ),
        Some(Resolution::Dlvsym) => assert!(
            columns.node.is_some(),
            "a library that versions its symbols gives each thread-local a `node`"
        ),
        Some(Resolution::Getter { .. }) | None => {
            panic!(
                "a thread-local is looked up by name: its library resolves by `dlsym` or `dlvsym`"
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use core::ffi::c_void;
    use core::ptr::NonNull;

    use super::Global;
    use crate::table::Entry;

    #[test]
    fn a_global_is_its_address_and_an_element_is_counted_from_it() {
        let mut ports = [10_u64, 20, 30];
        let addr = NonNull::from(&mut ports).cast::<c_void>();
        // SAFETY: `addr` is the array's address, and its elements are `u64`.
        let global = unsafe { Global::<u64>::from_addr(addr) };
        assert_eq!(global.as_ptr().cast(), addr);
        // SAFETY: 2 is below the array's length.
        let third = unsafe { global.element(2) };
        // SAFETY: the array is live.
        let third = unsafe { third.read() };
        assert_eq!(third, 30);
    }
}
