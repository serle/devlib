//! Failures a library reports through an error word of its own, and failures with no reason.
//!
//! The word is a thread-local of the library (DPDK's `rte_errno`) in place of the C library's
//! `errno`: what a catalogue row's `fails: { .., code: { library: <thread-local entry> } }`
//! names. The forms with no reason are `code: none` and `count`.
//!
//! The word is found by name, through the world's loader, and only when somebody asks: after a
//! failure an observer wants the code of, or when a test refuses the call and the word must
//! say why. A call nobody watches that succeeds, or fails, pays nothing for it.

use core::ffi::{c_int, c_void};
use core::fmt;
use core::marker::PhantomData;
use core::num::NonZeroI32;
use core::ptr::{self, NonNull};

use worldports::{Convention, NO_CODE, Stateless, World};

use crate::data::{PerThread, thread_word};

/// The failed answer is -1.
#[derive(Clone, Copy, Debug)]
pub struct MinusOne;

/// The failed answer is a null pointer.
#[derive(Clone, Copy, Debug)]
pub struct Null;

/// The failed answer is any negative number; a refusal answers -1.
#[derive(Clone, Copy, Debug)]
pub struct BelowZero;

/// The convention of a function that reports its failure code in the library's own thread-local
/// word `E`, and says that it failed by the answer `S` names ([`MinusOne`], [`Null`],
/// [`BelowZero`]).
///
/// It holds the world of the call it was made for, so `catalogue!` gives one to each call
/// (`.convention(..)`) and nothing keeps it.
pub struct ErrorWord<E, S> {
    world: *const c_void,
    find: unsafe fn(*const c_void, &'static str) -> NonNull<c_int>,
    entry: &'static str,
    _of: PhantomData<fn() -> (E, S)>,
}

impl<E, S> fmt::Debug for ErrorWord<E, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ErrorWord")
            .field("entry", &self.entry)
            .finish_non_exhaustive()
    }
}

/// The calling thread's word of `E`, through the world behind `world`.
///
/// # Safety
///
/// `world` points to a live `W`.
unsafe fn find<E, W>(world: *const c_void, entry: &'static str) -> NonNull<c_int>
where
    E: PerThread<Item = c_int>,
    W: World,
{
    // SAFETY: the caller's contract.
    let w = unsafe { &*world.cast::<W>() };
    match thread_word::<E, W>(w) {
        Ok(word) => word,
        // Going on would leave the caller reading the word of an earlier call.
        Err(e) => panic!(
            "{entry}: `{}` was not found ({e}), so a failure cannot say why",
            E::COLUMNS.symbol
        ),
    }
}

/// The word [`ErrorWord::over`] was given.
///
/// # Safety
///
/// `word` is that word's address.
unsafe fn held(word: *const c_void, _: &'static str) -> NonNull<c_int> {
    // SAFETY: it was made of a `NonNull`.
    unsafe { NonNull::new_unchecked(word.cast_mut().cast()) }
}

impl<E: PerThread<Item = c_int>, S> ErrorWord<E, S> {
    /// The convention of one call of the entry `entry`, made in `world`.
    ///
    /// # Safety
    ///
    /// The value is used for that one call and dropped before `world` is: it keeps the world's
    /// address with no lifetime.
    #[doc(hidden)]
    #[inline(always)]
    #[must_use]
    pub unsafe fn __of<W: World>(world: &W, entry: &'static str) -> Self {
        Self {
            world: ptr::from_ref(world).cast(),
            find: find::<E, W>,
            entry,
            _of: PhantomData,
        }
    }

    /// The convention over `word`, the calling thread's: what a simulated library answers
    /// through, which holds the word and needs no loader to find it.
    ///
    /// # Safety
    ///
    /// `word` is valid for reads and writes on this thread while the value lives.
    #[inline(always)]
    #[must_use]
    pub unsafe fn over(word: NonNull<c_int>) -> Self {
        Self {
            world: word.as_ptr().cast_const().cast(),
            find: held,
            entry: E::COLUMNS.symbol,
            _of: PhantomData,
        }
    }

    fn word(&self) -> NonNull<c_int> {
        // SAFETY: the contract of `__of`, or of `over`: the world, or the word, is live while this
        // value is.
        unsafe { (self.find)(self.world, self.entry) }
    }

    /// The code the word holds.
    fn read(&self) -> NonZeroI32 {
        // SAFETY: the word is this thread's, in a library that stays mapped.
        unsafe { code_in(self.word()) }
    }

    /// Stores `code` as the library would.
    fn write(&self, code: NonZeroI32) {
        // SAFETY: as in `read`; the library's own code writes the word on this thread only.
        unsafe { store(self.word(), code) };
    }
}

/// The code `word` holds; a failure that left 0 there has no code.
///
/// # Safety
///
/// `word` is valid for a read.
unsafe fn code_in(word: NonNull<c_int>) -> NonZeroI32 {
    // SAFETY: the caller's contract.
    let code = unsafe { word.as_ptr().read() };
    NonZeroI32::new(code).unwrap_or(NO_CODE)
}

/// Stores `code` in `word` as the library would; the failure with no code stores 0.
///
/// # Safety
///
/// `word` is valid for a write.
unsafe fn store(word: NonNull<c_int>, code: NonZeroI32) {
    let value = if code == NO_CODE { 0 } else { code.get() };
    // SAFETY: the caller's contract.
    unsafe { word.as_ptr().write(value) };
}

impl<E: PerThread<Item = c_int>> Convention<c_int> for ErrorWord<E, MinusOne> {
    fn fail(&self, code: NonZeroI32) -> c_int {
        self.write(code);
        -1
    }

    fn code(&self, answer: &c_int) -> Option<NonZeroI32> {
        (*answer == -1).then(|| self.read())
    }
}

impl<E: PerThread<Item = c_int>> Convention<c_int> for ErrorWord<E, BelowZero> {
    fn fail(&self, code: NonZeroI32) -> c_int {
        self.write(code);
        -1
    }

    fn code(&self, answer: &c_int) -> Option<NonZeroI32> {
        (*answer < 0).then(|| self.read())
    }
}

impl<E: PerThread<Item = c_int>, T> Convention<*mut T> for ErrorWord<E, Null> {
    fn fail(&self, code: NonZeroI32) -> *mut T {
        self.write(code);
        ptr::null_mut()
    }

    fn code(&self, answer: &*mut T) -> Option<NonZeroI32> {
        answer.is_null().then(|| self.read())
    }
}

impl<E: PerThread<Item = c_int>, T> Convention<*const T> for ErrorWord<E, Null> {
    fn fail(&self, code: NonZeroI32) -> *const T {
        self.write(code);
        ptr::null()
    }

    fn code(&self, answer: &*const T) -> Option<NonZeroI32> {
        answer.is_null().then(|| self.read())
    }
}

/// An entry whose one failed answer is a fixed value that carries no reason
/// (`rte_mem_virt2phy`'s `u64::MAX`): `catalogue!` implements it from the row's
/// `fails: { sentinel: V, code: none }`.
pub trait Marked<R> {
    /// The answer that says "failed".
    const SENTINEL: R;
}

/// The function answers entry `E`'s sentinel for a failure, and gives no reason: its one
/// failure is `FAILED`.
pub struct Unexplained<E>(PhantomData<fn() -> E>);

impl<E> Default for Unexplained<E> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<E> Clone for Unexplained<E> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<E> Copy for Unexplained<E> {}

impl<E> fmt::Debug for Unexplained<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Unexplained")
    }
}

impl<E> Stateless for Unexplained<E> {}

impl<R: PartialEq, E: Marked<R>> Convention<R> for Unexplained<E> {
    #[inline]
    fn fail(&self, _: NonZeroI32) -> R {
        E::SENTINEL
    }

    #[inline]
    fn code(&self, answer: &R) -> Option<NonZeroI32> {
        (*answer == E::SENTINEL).then_some(NO_CODE)
    }
}

/// The function answers how many it took, and a short count is an answer, not a failure: a
/// refusal answers 0, "none taken", which cannot be told from a true 0.
#[derive(Clone, Copy, Debug, Default)]
pub struct Count;

impl Stateless for Count {}

macro_rules! counts {
    ($($t:ty)*) => { $(
        impl Convention<$t> for Count {
            const READS_BACK: bool = false;

            #[inline]
            fn fail(&self, _: NonZeroI32) -> $t {
                0
            }

            #[inline]
            fn code(&self, _: &$t) -> Option<NonZeroI32> {
                None
            }
        }
    )* };
}
counts! { u16 u32 u64 usize }

#[cfg(test)]
mod tests {
    use core::num::NonZeroI32;

    use worldports::{Convention, NO_CODE};

    use super::{Count, Marked, Unexplained, code_in, store};

    enum Virt2Phy {}
    impl Marked<u64> for Virt2Phy {
        const SENTINEL: u64 = u64::MAX;
    }

    #[test]
    fn a_sentinel_with_no_reason_is_the_one_failure() {
        let fails = Unexplained::<Virt2Phy>::default();
        assert_eq!(fails.code(&0x1000), None);
        assert_eq!(fails.code(&u64::MAX), Some(NO_CODE));
        assert_eq!(fails.fail(NO_CODE), u64::MAX);
    }

    #[test]
    fn a_code_goes_into_the_librarys_word_and_comes_back() {
        let mut errno: core::ffi::c_int = 77;
        let word = core::ptr::NonNull::from(&mut errno);
        let code = NonZeroI32::new(12).expect("not zero");
        // SAFETY: (each call below) the word is this test's own.
        unsafe { store(word, code) };
        // SAFETY: as above.
        assert_eq!(unsafe { code_in(word) }, code);
        // A failure with no code leaves 0, as a library that gives no reason does; read back,
        // a 0 beside a failed answer is that same failure.
        // SAFETY: as above.
        unsafe { store(word, NO_CODE) };
        // SAFETY: as above.
        assert_eq!(unsafe { word.as_ptr().read() }, 0);
        // SAFETY: as above.
        assert_eq!(unsafe { code_in(word) }, NO_CODE);
    }

    #[test]
    fn a_count_is_never_a_failure_and_a_refusal_takes_none() {
        let code = NonZeroI32::new(5).expect("not zero");
        assert_eq!(<Count as Convention<u16>>::fail(&Count, code), 0);
        assert_eq!(<Count as Convention<u16>>::code(&Count, &0), None);
        const { assert!(!<Count as Convention<u16>>::READS_BACK) }
    }
}
