//! A word of an owner's that its trampolines reach: [`Anchor`].

use core::marker::PhantomData;
use core::ptr::NonNull;

/// A value at a fixed address for an owner's trampolines: what [`Door::set_handle`] is given
/// when the callbacks need more of the owner than the library's object (a row to call, say).
///
/// The value is on the heap and this is only its address, so the address and the right to
/// read through it stay good however the owner that holds the anchor is moved. A `Box` field
/// would not do: each move of a `Box` claims its allocation exclusively again, and the
/// pointer the table kept from before the move would no longer be allowed to read it.
///
/// Dropping an anchor frees nothing. An owner that has ended calls [`free`](Self::free); one
/// that never ended (forgotten, its end refused) leaves the value where the library's
/// callbacks may still read it.
///
/// [`Door::set_handle`]: super::Door::set_handle
pub struct Anchor<V> {
    at: NonNull<V>,
    owns: PhantomData<V>,
}

impl<V> Anchor<V> {
    /// Puts `value` on the heap, for good unless [`free`](Self::free) is called.
    #[must_use]
    pub fn new(value: V) -> Self {
        Self {
            at: NonNull::from(Box::leak(Box::new(value))),
            owns: PhantomData,
        }
    }

    /// Where the value is, never null: the word a door keeps for the trampolines.
    #[must_use]
    pub const fn as_ptr(&self) -> *mut V {
        self.at.as_ptr()
    }

    /// Frees the value.
    ///
    /// # Safety
    ///
    /// Nothing reads the value again: the owner has ended, so the library runs no more of
    /// its callbacks. It is called at most once.
    pub unsafe fn free(&mut self) {
        // SAFETY: the allocation `new` leaked, freed this once by the contract.
        drop(unsafe { Box::from_raw(self.at.as_ptr()) });
    }
}

impl<V> core::ops::Deref for Anchor<V> {
    type Target = V;
    fn deref(&self) -> &V {
        // SAFETY: live until `free`, whose caller uses the anchor no more; only ever shared.
        unsafe { self.at.as_ref() }
    }
}

impl<V> core::fmt::Debug for Anchor<V> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("Anchor").field(&self.at).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::Anchor;

    /// The pointer taken before the anchor moves still reads after it, and after a second
    /// move: the shape an owner has when it is returned from its constructor and reshaped.
    #[test]
    fn the_word_outlives_moves_of_its_owner() {
        struct Owner {
            hold: Anchor<u32>,
        }
        let hold = Anchor::new(7);
        let word = hold.as_ptr();
        let owner = Owner { hold };
        let mut moved = Box::new(owner);
        // SAFETY: the value is live; nothing writes it.
        assert_eq!(unsafe { *word }, 7);
        assert_eq!(*moved.hold, 7);
        // SAFETY: nothing reads the value again.
        unsafe { moved.hold.free() };
    }
}
