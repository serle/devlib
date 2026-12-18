//! A message's length: [`MsgLen`].

use core::num::NonZeroU32;

/// A message's length: 1 to 2^31 - 1 bytes.
///
/// Zero is a request of its own (the `_empty` forms of [`Wqe`](crate::Wqe)): the card reads a
/// data segment of no bytes as an error. Bit 31 of a segment's byte count marks data in the
/// request itself, so a longer length would be read as something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MsgLen(NonZeroU32);

impl MsgLen {
    /// The longest: 2^31 - 1.
    pub const MAX: Self = Self::new(i32::MAX.cast_unsigned()).unwrap();
    /// 8: an atomic's.
    pub const ATOMIC: Self = Self::new(8).unwrap();

    /// The length `len`; `None` for zero and for one over [`MAX`](Self::MAX).
    #[must_use]
    pub const fn new(len: u32) -> Option<Self> {
        match NonZeroU32::new(len) {
            Some(some) if len <= i32::MAX.cast_unsigned() => Some(Self(some)),
            _ => None,
        }
    }

    /// The length as a number.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

impl TryFrom<u32> for MsgLen {
    type Error = MsgLenError;

    fn try_from(len: u32) -> Result<Self, MsgLenError> {
        match Self::new(len) {
            Some(len) => Ok(len),
            None if len == 0 => Err(MsgLenError::Zero),
            None => Err(MsgLenError::TooLong {
                len: u64::from(len),
            }),
        }
    }
}

impl TryFrom<usize> for MsgLen {
    type Error = MsgLenError;

    fn try_from(len: usize) -> Result<Self, MsgLenError> {
        let short = u32::try_from(len).map_err(|_| MsgLenError::TooLong { len: len as u64 })?;
        Self::try_from(short)
    }
}

impl From<MsgLen> for u32 {
    fn from(len: MsgLen) -> Self {
        len.get()
    }
}

impl From<MsgLen> for usize {
    fn from(len: MsgLen) -> Self {
        len.get() as Self
    }
}

/// Why a number is no [`MsgLen`]. These are the only two ways, so a `match` needs no other arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MsgLenError {
    /// No bytes: a request of its own.
    #[error("a message of no bytes: use the `_empty` form")]
    Zero,
    /// Over [`MsgLen::MAX`].
    #[error("{len} bytes: a message is at most 2^31 - 1")]
    TooLong {
        /// The length given.
        len: u64,
    },
}

#[cfg(test)]
mod tests {
    use super::{MsgLen, MsgLenError};

    #[test]
    fn a_length_is_one_to_two_to_the_31_less_one() {
        assert_eq!(MsgLen::try_from(0_u32), Err(MsgLenError::Zero));
        let marked = 0x8000_0004_u32;
        let refused = MsgLenError::TooLong {
            len: u64::from(marked),
        };
        assert_eq!(MsgLen::try_from(marked), Err(refused));
        let wide = 1_usize << 32;
        let refused = MsgLenError::TooLong { len: wide as u64 };
        assert_eq!(MsgLen::try_from(wide), Err(refused));
        assert_eq!(MsgLen::try_from(0x7fff_ffff_u32), Ok(MsgLen::MAX));
        assert_eq!(usize::from(MsgLen::ATOMIC), 8);
    }
}
