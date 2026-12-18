//! An answer that holds a failure code: what lets a function that returns a type of its own
//! (`CUresult`) be read, and refused, as one that returns a plain integer is.

use core::ffi::c_int;
use core::num::NonZeroI32;

use worldports::{Convention, Stateless};

/// An answer's type that holds a code: 0 for success, and any other number says why not.
///
/// The integers C returns codes in have it. A family implements it for an answer type of its
/// own, a newtype over one of them.
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not say which code it holds",
    note = "`fails: {{ code: returned }}` reads the answer through `devlib::AsCode`: implement it for the answer's type"
)]
pub trait AsCode: Sized {
    /// The number the answer holds.
    fn as_code(&self) -> i32;

    /// The answer that holds `code`.
    fn from_code(code: NonZeroI32) -> Self;
}

impl AsCode for c_int {
    #[inline(always)]
    fn as_code(&self) -> i32 {
        *self
    }

    #[inline(always)]
    fn from_code(code: NonZeroI32) -> Self {
        code.get()
    }
}

impl AsCode for u32 {
    #[inline(always)]
    fn as_code(&self) -> i32 {
        self.cast_signed()
    }

    #[inline(always)]
    fn from_code(code: NonZeroI32) -> Self {
        code.get().cast_unsigned()
    }
}

/// The function returns its failure code, and 0 for success: worldports' `ByCode`, for any
/// answer that is [`AsCode`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Returned;

impl Stateless for Returned {}

impl<R: AsCode> Convention<R> for Returned {
    #[inline]
    fn fail(&self, code: NonZeroI32) -> R {
        R::from_code(code)
    }

    #[inline]
    fn code(&self, answer: &R) -> Option<NonZeroI32> {
        NonZeroI32::new(answer.as_code())
    }
}

#[cfg(test)]
mod tests {
    use core::num::NonZeroI32;

    use worldports::Convention;

    use super::{AsCode, Returned};

    /// An answer of a type of its own, as a family declares one.
    #[derive(Debug, PartialEq, Eq)]
    struct Status(u32);

    impl AsCode for Status {
        fn as_code(&self) -> i32 {
            self.0.cast_signed()
        }

        fn from_code(code: NonZeroI32) -> Self {
            Self(code.get().cast_unsigned())
        }
    }

    #[test]
    fn an_answer_of_its_own_type_is_read_and_made_as_an_integer_is() {
        let two = NonZeroI32::new(2).expect("2 is not 0");
        assert_eq!(Returned.code(&Status(0)), None);
        assert_eq!(Returned.code(&Status(2)), Some(two));
        assert_eq!(Convention::<Status>::fail(&Returned, two), Status(2));
        assert_eq!(Returned.code(&0_i32), None);
        assert_eq!(Returned.code(&-5_i32), NonZeroI32::new(-5));
        assert_eq!(Convention::<u32>::fail(&Returned, two), 2);
        // A code above `i32::MAX` in an unsigned answer is still a failure.
        assert!(Returned.code(&u32::MAX).is_some());
    }
}
