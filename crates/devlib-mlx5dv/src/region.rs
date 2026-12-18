//! The memory a request names: a [`Region`] of this side's, the [`Local`] ranges inside it, and
//! a [`Remote`] address of the peer's.

use core::marker::PhantomData;
use core::num::NonZeroU64;

use crate::length::MsgLen;

/// Registered memory, as the send queue it was asked of sees it: its addresses as the card
/// knows them, its key, and the longest message the port carries.
///
/// [`Sq::region`](crate::Sq::region) and [`Sq::part`](crate::Sq::part) make it. It borrows the
/// registration, so neither it nor a [`Local`] of it outlives that.
///
/// ```compile_fail,E0505
/// use devlib_ibverbs::Mr;
/// use devlib_mlx5dv::{LocalError, MsgLen, Sq};
///
/// fn gone<W: worldports::World>(sq: &Sq<W>, mr: Mr<W>) -> Result<(), LocalError> {
///     let local = sq.region(&mr)?.local(0, MsgLen::ATOMIC)?;
///     drop(mr); // `local` still names it
///     println!("{local:?}");
///     Ok(())
/// }
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Region<'r> {
    iova: u64,
    len: NonZeroU64,
    lkey: u32,
    max_msg: MsgLen,
    registration: PhantomData<&'r ()>,
}

impl<'r> Region<'r> {
    /// `len` bytes from `iova` under `lkey`, for a port that carries `max_msg` bytes.
    ///
    /// The range does not pass the end of the address space: a registration's never does.
    pub(crate) fn new(iova: u64, len: NonZeroU64, lkey: u32, max_msg: MsgLen) -> Self {
        Self {
            iova,
            len,
            lkey,
            max_msg,
            registration: PhantomData,
        }
    }

    /// The `len` bytes at `offset`.
    ///
    /// The bounds are checked here and not by a post: a path that sends the same bytes again
    /// makes its `Local` once.
    ///
    /// # Errors
    ///
    /// [`LocalError::OutOfRegion`] and [`LocalError::OverMaxMsg`].
    #[inline]
    pub fn local(&self, offset: u64, len: MsgLen) -> Result<Local<'r>, LocalError> {
        if len > self.max_msg {
            return Err(LocalError::OverMaxMsg {
                len: len.get(),
                max: self.max_msg.get(),
            });
        }
        let region = self.len.get();
        // Never `offset + len`, which could pass the end of `u64`.
        if offset > region || u64::from(len.get()) > region - offset {
            return Err(LocalError::OutOfRegion {
                offset,
                len: len.get(),
                region,
            });
        }
        Ok(Local {
            iova: self.iova + offset,
            len,
            lkey: self.lkey,
            registration: PhantomData,
        })
    }

    /// The address the card knows the first byte by.
    #[must_use]
    pub fn iova(&self) -> u64 {
        self.iova
    }

    /// How many bytes.
    #[must_use]
    pub fn len(&self) -> NonZeroU64 {
        self.len
    }

    /// The registration's key.
    #[must_use]
    pub fn lkey(&self) -> u32 {
        self.lkey
    }
}

/// Bytes of this side's that a request reads or writes: a range inside a [`Region`], no longer
/// than the port carries. Only [`Region::local`] makes one.
#[derive(Clone, Copy, Debug)]
pub struct Local<'r> {
    iova: u64,
    len: MsgLen,
    lkey: u32,
    registration: PhantomData<&'r ()>,
}

impl Local<'_> {
    /// The address the card knows the first byte by.
    #[must_use]
    pub fn iova(&self) -> u64 {
        self.iova
    }

    /// How many bytes.
    #[must_use]
    pub fn len(&self) -> MsgLen {
        self.len
    }

    /// The registration's key.
    #[must_use]
    pub fn lkey(&self) -> u32 {
        self.lkey
    }
}

/// Bytes of the peer's, as the peer told them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remote {
    /// The address the peer's card knows them by: its registration's `iova()` plus an offset.
    pub iova: u64,
    /// The peer registration's `rkey()`.
    pub rkey: u32,
}

/// Why a range is no [`Local`], or a registration no [`Region`] of this queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LocalError {
    /// The registration is of another protection domain than the queue pair's: the card would
    /// refuse its key.
    #[error("the memory is registered in another protection domain than the queue pair's")]
    OtherDomain,
    /// The part names no bytes.
    #[error("the part names no bytes")]
    Empty,
    /// The range is not inside the region.
    #[error("{len} bytes at offset {offset}: outside the region's {region} bytes")]
    OutOfRegion {
        /// Where the range starts.
        offset: u64,
        /// How long it is.
        len: u32,
        /// How long the region is.
        region: u64,
    },
    /// The range is longer than the port carries in one message.
    #[error("{len} bytes: the port carries at most {max} in one message")]
    OverMaxMsg {
        /// How long the range is.
        len: u32,
        /// What the port carries.
        max: u32,
    },
}

#[cfg(test)]
mod tests {
    use core::num::NonZeroU64;

    use super::{LocalError, Region};
    use crate::length::MsgLen;

    fn region(iova: u64, len: u64) -> Region<'static> {
        let len = NonZeroU64::new(len).unwrap();
        Region::new(iova, len, 7, MsgLen::new(1 << 30).unwrap())
    }

    #[test]
    fn a_local_lies_in_its_region_to_the_last_byte() {
        let one = MsgLen::new(1).unwrap();
        let wide = region(0x10_0000, 3 << 30);
        let last = wide.local((3 << 30) - 1, one).unwrap();
        assert_eq!(last.iova(), 0x10_0000 + (3 << 30) - 1);
        for offset in [3 << 30, u64::MAX] {
            let refused = LocalError::OutOfRegion {
                offset,
                len: 1,
                region: 3 << 30,
            };
            assert_eq!(wide.local(offset, one).unwrap_err(), refused);
        }
        // A region that ends where the address space does.
        let top = region(u64::MAX - 63, 64);
        let whole = MsgLen::new(64).unwrap();
        assert_eq!(top.local(0, whole).unwrap().iova(), u64::MAX - 63);
        assert!(top.local(1, whole).is_err());
    }

    #[test]
    fn a_local_is_no_longer_than_the_port_carries() {
        let wide = region(0, 3 << 30);
        let over = MsgLen::new((1 << 30) + 1).unwrap();
        assert!(wide.local(0, MsgLen::new(1 << 30).unwrap()).is_ok());
        let refused = LocalError::OverMaxMsg {
            len: (1 << 30) + 1,
            max: 1 << 30,
        };
        assert_eq!(wide.local(0, over).unwrap_err(), refused);
    }
}
