//! The ways a library's function says it failed that the world contract does not ship: what a
//! catalogue row's `fails:` names beyond worldports' own conventions.

use core::fmt;
use core::marker::PhantomData;
use core::num::NonZeroI32;

use worldports::{Convention, NO_CODE, Stateless};

use crate::AsCode;
pub use crate::as_code::Returned;

/// An entry some of whose non-zero answers are news, not failures (`cuStreamQuery`'s
/// `NOT_READY`): `catalogue!` implements it from the row's `except:`.
pub trait Judged {
    /// The answers that are no failure, beside 0.
    const NEWS: &'static [NonZeroI32];
}

/// The function returns its failure code, and 0 for success; the answers entry `E` lists as
/// news are successes too.
pub struct ReturnedExcept<E>(PhantomData<fn() -> E>);

impl<E> Default for ReturnedExcept<E> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<E> Clone for ReturnedExcept<E> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<E> Copy for ReturnedExcept<E> {}

impl<E> fmt::Debug for ReturnedExcept<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ReturnedExcept")
    }
}

impl<E> Stateless for ReturnedExcept<E> {}

impl<E: Judged, R: AsCode> Convention<R> for ReturnedExcept<E> {
    #[inline]
    fn fail(&self, code: NonZeroI32) -> R {
        R::from_code(code)
    }

    #[inline]
    fn code(&self, answer: &R) -> Option<NonZeroI32> {
        NonZeroI32::new(answer.as_code()).filter(|code| !E::NEWS.contains(code))
    }
}

/// The function returns its failure code negated (`-ENOMEM`), and 0 or more for success; the
/// codes entry `E` lists as news are no failure either (`-EAGAIN` from a call that is polled
/// until it is done).
pub struct NegatedErrnoExcept<E>(PhantomData<fn() -> E>);

impl<E> Default for NegatedErrnoExcept<E> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<E> Clone for NegatedErrnoExcept<E> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<E> Copy for NegatedErrnoExcept<E> {}

impl<E> fmt::Debug for NegatedErrnoExcept<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NegatedErrnoExcept")
    }
}

impl<E> Stateless for NegatedErrnoExcept<E> {}

macro_rules! negated_errno_except {
    ($($t:ty)*) => { $(
        impl<E: Judged> Convention<$t> for NegatedErrnoExcept<E> {
            #[inline]
            fn fail(&self, code: NonZeroI32) -> $t {
                // No code is too long to negate except the one no library has.
                <$t>::from(code.get()).checked_neg().unwrap_or(-1)
            }

            #[inline]
            fn code(&self, answer: &$t) -> Option<NonZeroI32> {
                if *answer >= 0 {
                    return None;
                }
                // An answer too long for a code is still a failure.
                let code = answer
                    .checked_neg()
                    .and_then(|code| i32::try_from(code).ok())
                    .and_then(NonZeroI32::new)
                    .unwrap_or(NO_CODE);
                (!E::NEWS.contains(&code)).then_some(code)
            }
        }
    )* };
}
negated_errno_except! { i32 i64 }

/// The function answers a code of its own type, and a negative answer is the failure's code.
///
/// Zero and every positive answer are news, not failures. Vulkan's `VkResult` is the case:
/// `SUCCESS` 0, `NOT_READY` 1, `TIMEOUT` 2, `INCOMPLETE` 5; `ERROR_OUT_OF_HOST_MEMORY` -1.
#[derive(Clone, Copy, Debug, Default)]
pub struct Negative;

impl Stateless for Negative {}

impl<R: AsCode> Convention<R> for Negative {
    #[inline]
    fn fail(&self, code: NonZeroI32) -> R {
        R::from_code(code)
    }

    #[inline]
    fn code(&self, answer: &R) -> Option<NonZeroI32> {
        NonZeroI32::new(answer.as_code()).filter(|code| code.get() < 0)
    }
}

/// The function returns its failure code negated (`-ENOMEM`), or a bare -1 that gives no
/// reason; 0 or more is success.
///
/// The bare -1 is the failure `FAILED`, so the one code such a function cannot report is the
/// one whose number is 1 (`EPERM`): `catalogue!` refuses it in the row.
#[derive(Clone, Copy, Debug, Default)]
pub struct NegatedOrBare;

impl Stateless for NegatedOrBare {}

/// Checks, at build time, that `code` can be told from the bare -1 of `entry`, a function that
/// answers a negated code or a bare -1: the code is not the one whose number is 1, under any
/// name.
///
/// # Panics
///
/// At compile time, when `code` is 1.
#[doc(hidden)]
#[track_caller]
pub const fn check_bare_code(entry: &'static str, code: NonZeroI32) {
    let _ = entry;
    assert!(
        code.get() != 1,
        "a function that answers a bare -1 for a failure with no reason lists no code whose number is 1: negated, that code is the bare -1, and the row lists `FAILED` for it"
    );
}

macro_rules! negated_or_bare {
    ($($t:ty)*) => { $(
        impl Convention<$t> for NegatedOrBare {
            #[inline]
            fn fail(&self, code: NonZeroI32) -> $t {
                if code == NO_CODE {
                    return -1;
                }
                // No code is too long to negate except the one no library has.
                <$t>::from(code.get()).checked_neg().unwrap_or(-1)
            }

            #[inline]
            fn code(&self, answer: &$t) -> Option<NonZeroI32> {
                match *answer {
                    0.. => None,
                    -1 => Some(NO_CODE),
                    // An answer too long for a code is still a failure.
                    other => Some(
                        other
                            .checked_neg()
                            .and_then(|code| i32::try_from(code).ok())
                            .and_then(NonZeroI32::new)
                            .unwrap_or(NO_CODE),
                    ),
                }
            }
        }
    )* };
}
negated_or_bare! { i32 i64 }

#[cfg(test)]
mod tests {
    use core::num::NonZeroI32;

    use worldports::{Convention, NO_CODE};

    use super::{
        Judged, NegatedErrnoExcept, NegatedOrBare, Negative, ReturnedExcept, check_bare_code,
    };

    #[test]
    fn a_negative_answer_is_its_own_code_and_zero_or_positive_is_news() {
        let out_of_host_memory = NonZeroI32::new(-1).unwrap();
        assert_eq!(Convention::<i32>::fail(&Negative, out_of_host_memory), -1);
        assert_eq!(Negative.code(&-1_i32), Some(out_of_host_memory));
        assert_eq!(
            Negative.code(&-1_000_072_003_i32).map(NonZeroI32::get),
            Some(-1_000_072_003)
        );
        // SUCCESS, NOT_READY, TIMEOUT, INCOMPLETE: answers, not failures.
        for news in [0_i32, 1, 2, 5] {
            assert_eq!(Negative.code(&news), None);
        }
    }

    #[test]
    fn a_bare_minus_one_is_the_failure_with_no_reason_and_any_other_negative_a_code() {
        let enomem = NonZeroI32::new(12).unwrap();
        assert_eq!(Convention::<i32>::fail(&NegatedOrBare, enomem), -12);
        assert_eq!(Convention::<i32>::fail(&NegatedOrBare, NO_CODE), -1);
        assert_eq!(Convention::<i64>::fail(&NegatedOrBare, NO_CODE), -1);
        assert_eq!(NegatedOrBare.code(&-12_i32), Some(enomem));
        assert_eq!(NegatedOrBare.code(&-1_i32), Some(NO_CODE));
        assert_eq!(NegatedOrBare.code(&0_i32), None);
        assert_eq!(NegatedOrBare.code(&3_i32), None);
        assert_eq!(NegatedOrBare.code(&-(1_i64 << 40)), Some(NO_CODE));
        assert_eq!(NegatedOrBare.code(&i32::MIN), Some(NO_CODE));
    }

    #[test]
    fn a_code_too_long_to_negate_is_still_a_failure() {
        let longest = NonZeroI32::new(i32::MIN).unwrap();
        assert_eq!(Convention::<i32>::fail(&NegatedOrBare, longest), -1);
        assert_eq!(Convention::<i64>::fail(&NegatedOrBare, longest), 1 << 31);
    }

    #[test]
    fn any_code_but_the_one_numbered_one_is_told_from_the_bare_answer() {
        check_bare_code("acme_close", NonZeroI32::new(2).unwrap());
        check_bare_code("acme_close", NO_CODE);
    }

    #[test]
    #[should_panic(expected = "lists no code whose number is 1")]
    fn the_code_numbered_one_is_refused_under_any_name() {
        // A family's own name for 1, which the macro's check of the word `EPERM` cannot see.
        const ACME_DENIED: NonZeroI32 = NonZeroI32::new(1).unwrap();
        check_bare_code("acme_close", ACME_DENIED);
    }

    enum Query {}
    impl Judged for Query {
        const NEWS: &'static [NonZeroI32] = &[NonZeroI32::new(600).unwrap()];
    }

    #[test]
    fn negated_news_is_no_failure_and_any_other_negated_code_is() {
        // 600 is this entry's news: "call again".
        let fails = NegatedErrnoExcept::<Query>::default();
        assert_eq!(fails.code(&0_i32), None);
        assert_eq!(fails.code(&7_i32), None);
        assert_eq!(fails.code(&-600_i32), None, "news");
        assert_eq!(fails.code(&-600_i64), None);
        assert_eq!(fails.code(&-22_i32), NonZeroI32::new(22));
        assert_eq!(fails.code(&i32::MIN), Some(NO_CODE));
        assert_eq!(
            Convention::<i32>::fail(&fails, NonZeroI32::new(22).unwrap()),
            -22
        );
    }

    #[test]
    fn news_is_no_failure_and_any_other_code_is() {
        let fails = ReturnedExcept::<Query>::default();
        assert_eq!(fails.code(&0_i32), None);
        assert_eq!(fails.code(&600_i32), None);
        assert_eq!(fails.code(&600_u32), None);
        assert_eq!(fails.code(&2_i32), NonZeroI32::new(2));
        assert_eq!(
            Convention::<i32>::fail(&fails, NonZeroI32::new(2).unwrap()),
            2
        );
    }
}
