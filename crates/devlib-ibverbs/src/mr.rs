//! A memory registration: [`Mr`], declared by an [`MrSpec`], over a [`Range`] the caller keeps.
//!
//! A registration tells the card it may reach a range of memory, and answers two keys: the
//! lkey, which this side puts in its own requests, and the rkey, which a peer needs. The `Mr`
//! holds a count of its protection domain; the memory itself is the caller's, who keeps it
//! mapped until the registration is gone.

use core::ffi::{c_int, c_void};
use core::fmt;
use core::marker::PhantomData;
use core::num::NonZeroU64;
use core::ptr::NonNull;
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd};

use devlib::errno::EOPNOTSUPP;
use devlib::{Binds, Counted, Creator, MayBind, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{
    Bound, advise_mr, ibv_dereg_mr, ibv_reg_dmabuf_mr, ibv_reg_mr, ibv_reg_mr_iova2,
};
use crate::device::Pd;
use crate::error::{CreateError, DestroyError, ended, forked, invalid};

/// The access flags only a newer kernel knows (`IBV_ACCESS_OPTIONAL_RANGE`): `ibv_reg_mr`
/// drops them where the kernel lacks them, and `ibv_reg_mr_iova2` passes them on.
const OPTIONAL: u32 = ((1 << 30) - 1) ^ ((1 << 20) - 1);

/// The memory a registration names: host bytes, or a range of a dma-buf.
///
/// The registration does not own it: whoever registers keeps it mapped, and never frees it,
/// until the registration is gone ([`Mr::register`]'s contract).
#[derive(Debug, Clone, Copy)]
pub enum Range<'f> {
    /// `len` host bytes from `addr`.
    Host {
        /// Where the bytes start.
        addr: NonNull<u8>,
        /// How many bytes.
        len: usize,
    },
    /// `len` bytes from `offset` in the dma-buf `fd`. The card takes its own reference to the
    /// buffer, so the descriptor need live only for the call.
    Dmabuf {
        /// The buffer.
        fd: BorrowedFd<'f>,
        /// Where in the buffer the range starts.
        offset: u64,
        /// How many bytes.
        len: usize,
    },
}

impl Range<'_> {
    /// How many bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        match *self {
            Self::Host { len, .. } | Self::Dmabuf { len, .. } => len,
        }
    }

    /// Whether the range holds no byte.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

mod sealed {
    /// The two kinds of access.
    pub trait Access {}
}

/// What the card may do to a registration's bytes, in its type: [`ReadWrite`] or [`ReadOnly`].
pub trait Granted: sealed::Access {
    /// The access flags this kind refuses at registration (`EINVAL`, before the library is
    /// called).
    const REFUSED: abi::ibv_access_flags;
}

/// The card may write the bytes: a receive, a read's response, a peer's write. The default.
#[derive(Debug)]
pub enum ReadWrite {}

/// The card only reads the bytes: registered with none of `LOCAL_WRITE`, `REMOTE_WRITE` and
/// `REMOTE_ATOMIC`, so the card refuses any request that would write them.
#[derive(Debug)]
pub enum ReadOnly {}

impl sealed::Access for ReadWrite {}
impl sealed::Access for ReadOnly {}

impl Granted for ReadWrite {
    const REFUSED: abi::ibv_access_flags = abi::ibv_access_flags::empty();
}

impl Granted for ReadOnly {
    const REFUSED: abi::ibv_access_flags = abi::ibv_access_flags::LOCAL_WRITE
        .union(abi::ibv_access_flags::REMOTE_WRITE)
        .union(abi::ibv_access_flags::REMOTE_ATOMIC);
}

/// A registration, declared: its domain, the range it names, the card's access and its iova
/// (the address the card knows the first byte by).
///
/// The call follows the range's kind, `iova` and `access`:
///
/// | range | `iova` | call |
/// |---|---|---|
/// | host | `None` | `ibv_reg_mr`; `ibv_reg_mr_iova2` where `access` has a flag only it passes on and the library has it. The iova is the memory's address |
/// | host | `Some(i)` | `ibv_reg_mr_iova2` (`EOPNOTSUPP` when the library lacks it) |
/// | dma-buf | `None` or `Some(i)` | `ibv_reg_dmabuf_mr` at iova 0 or `i` (`EOPNOTSUPP` when the library lacks it) |
pub struct MrSpec<'a, W: World> {
    /// The protection domain.
    pub pd: &'a Pd<W>,
    /// The memory the registration names.
    pub range: Range<'a>,
    /// What the card, and through it a peer, may do to the bytes.
    pub access: abi::ibv_access_flags,
    /// The address the card knows the first byte by; `None` for the memory's own. For host
    /// memory the kernel wants it to share the memory's offset in a page.
    pub iova: Option<u64>,
}

impl<W: World> Clone for MrSpec<'_, W> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<W: World> Copy for MrSpec<'_, W> {}

impl<W: World> fmt::Debug for MrSpec<'_, W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MrSpec")
            .field("pd", &self.pd)
            .field("range", &self.range)
            .field("access", &self.access)
            .field("iova", &self.iova)
            .finish()
    }
}

/// The registration an [`Mr`] owns, with the count it holds of its domain.
struct Registered<W: World> {
    raw: NonNull<abi::ibv_mr>,
    lib: Bound<W, One<ibv_dereg_mr>>,
    pd: Pd<W>,
    host: Option<NonNull<u8>>,
    iova: u64,
    len: NonZeroU64,
    lkey: u32,
    rkey: u32,
}

// SAFETY: the library's objects may be used from any thread; `Registered` is reached only
// through its `Counted`, which has one count (an `Mr` is not `Clone`) and undoes it once.
unsafe impl<W: World> Send for Registered<W> {}
// SAFETY: as above: `&Registered` reads its own fields.
unsafe impl<W: World> Sync for Registered<W> {}

impl<W: World> Undo for Registered<W> {
    const WHAT: &str = "ibv_mr";
    type World = W;
    fn world(&self) -> &W {
        self.lib.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the region is live, and its one owner is going.
        let code = unsafe { self.lib.always().ibv_dereg_mr(self.raw.as_ptr()) };
        Undone::by_code(code)
    }
}

/// A registration, owned: deregistered when dropped.
///
/// It records, as it registers, everything its getters answer: the keys, the length and the
/// iova it was registered with, which `ibv_mr` does not hold.
///
/// - Neither `Copy` nor `Clone`: one value, one registration. It holds a count of its
///   [`Pd`].
/// - Refused before the library is called, each `EINVAL` with the spec back in the error: a
///   zero length; an `access` with a flag `A` refuses; a range that passes the end of the
///   address space; a length of `usize::MAX`, the implicit on-demand form, which names no
///   range of the caller's.
/// - The drop's call is told to the world and always made: a test can refuse
///   [`deregister`](Self::deregister), never a drop. If the drop's call fails the registration
///   is leaked, and the card may still reach the range: release the memory only after
///   `deregister` answered `Ok`.
/// - In a process that did not register it a drop calls nothing: a forked child shares the
///   parent's command descriptor, so deregistering there would end the parent's registration.
/// - Dropping an `Mr` does not tell a peer its rkey died. Revoke a grant before dropping the
///   `Mr` behind it.
pub struct Mr<W: World, A: Granted = ReadWrite> {
    counted: Counted<Registered<W>>,
    access: PhantomData<fn() -> A>,
}

impl<W: World, A: Granted> Mr<W, A> {
    /// Registers `spec.range` by the call its kind, `spec.iova` and `spec.access` pick (see
    /// [`MrSpec`]).
    ///
    /// # Errors
    ///
    /// `EINVAL` for a spec refused before the call; `EOPNOTSUPP` where the library lacks the
    /// entry the spec needs; otherwise the library's own failure. The spec comes back in the
    /// error.
    ///
    /// # Safety
    ///
    /// The range stays mapped, and is neither freed nor reused for other memory, until this
    /// registration is gone: [`deregister`](Self::deregister) answered `Ok`, or the drop ran
    /// and its call succeeded. A host range of a shared file mapping registered writable is
    /// refused by the kernel (`EFAULT`); the contract still holds for any range it accepts.
    #[track_caller]
    pub unsafe fn register<'a, T>(
        lib: &Bound<W, T>,
        spec: MrSpec<'a, W>,
    ) -> Result<Self, CreateError<MrSpec<'a, W>>>
    where
        T: Binds<ibv_reg_mr>
            + MayBind<ibv_reg_mr_iova2>
            + MayBind<ibv_reg_dmabuf_mr>
            + Binds<ibv_dereg_mr>,
    {
        let refuse = |entry: &'static str, source: io::Error| CreateError {
            entry,
            spec,
            source,
        };
        let Some(creator) = Creator::over(lib.world(), [spec.pd.creator()]) else {
            return Err(refuse(ibv_reg_mr::ENTRY, forked()));
        };
        let length = spec.range.len();
        let Some(len) = NonZeroU64::new(length as u64) else {
            return Err(refuse(ibv_reg_mr::ENTRY, invalid()));
        };
        let host = match spec.range {
            Range::Host { addr, .. } => Some(addr),
            Range::Dmabuf { .. } => None,
        };
        let start = match (host, spec.iova) {
            (_, Some(iova)) => iova,
            (Some(addr), None) => addr.addr().get() as u64,
            (None, None) => 0,
        };
        let access = spec.access;
        let refused = access.bits() & A::REFUSED.bits() != 0;
        // The implicit on-demand form names the whole address space (`SIZE_MAX` bytes): no
        // range of the caller's, so refused.
        let implicit = length == usize::MAX;
        if refused || implicit || start.checked_add(len.get() - 1).is_none() {
            return Err(refuse(ibv_reg_mr::ENTRY, invalid()));
        }
        let pd = spec.pd.as_non_null().as_ptr();
        let (entry, registered) = match spec.range {
            Range::Host { addr, .. } => {
                let addr = addr.as_ptr().cast::<c_void>();
                let newer = lib.offered::<ibv_reg_mr_iova2>();
                match (spec.iova, newer) {
                    (None, Some(newer)) if access.bits() & OPTIONAL != 0 => (
                        ibv_reg_mr_iova2::ENTRY,
                        // SAFETY: the domain is live (the spec borrows a count of it); the
                        // range is the caller's, mapped for the registration's life.
                        unsafe { newer.ibv_reg_mr_iova2(pd, addr, length, start, access.bits()) },
                    ),
                    (None, _) => {
                        let flags = access.bits().cast_signed();
                        // SAFETY: as above.
                        (ibv_reg_mr::ENTRY, unsafe {
                            lib.ibv_reg_mr(pd, addr, length, flags)
                        })
                    }
                    (Some(_), Some(newer)) => (
                        ibv_reg_mr_iova2::ENTRY,
                        // SAFETY: as above.
                        unsafe { newer.ibv_reg_mr_iova2(pd, addr, length, start, access.bits()) },
                    ),
                    (Some(_), None) => {
                        return Err(refuse(ibv_reg_mr_iova2::ENTRY, unsupported()));
                    }
                }
            }
            Range::Dmabuf { fd, offset, .. } => {
                let Some(dmabuf) = lib.offered::<ibv_reg_dmabuf_mr>() else {
                    return Err(refuse(ibv_reg_dmabuf_mr::ENTRY, unsupported()));
                };
                let flags = access.bits().cast_signed();
                let fd: c_int = fd.as_raw_fd();
                (
                    ibv_reg_dmabuf_mr::ENTRY,
                    // SAFETY: the domain is live; the descriptor is borrowed for the call.
                    unsafe { dmabuf.ibv_reg_dmabuf_mr(pd, offset, length, start, fd, flags) },
                )
            }
        };
        let Some(registered) = NonNull::new(registered) else {
            return Err(refuse(entry, io::Error::last_os_error()));
        };
        // SAFETY: the library answered a live `ibv_mr`.
        let made = unsafe { registered.read() };
        Ok(Self {
            counted: Counted::with_creator(
                Registered {
                    raw: registered,
                    lib: lib.only::<ibv_dereg_mr>(),
                    pd: spec.pd.clone(),
                    host,
                    iova: start,
                    len,
                    lkey: made.lkey,
                    rkey: made.rkey,
                },
                creator,
            ),
            access: PhantomData,
        })
    }

    /// Deregisters now. Once it answers `Ok` the card reaches the range no more, and the
    /// caller may release the memory.
    ///
    /// # Errors
    ///
    /// The library's failure, or `EPERM` in a process that did not register it, where no call
    /// is made. The `Mr` comes back in the error, still registered.
    #[track_caller]
    pub fn deregister(self) -> Result<(), DestroyError<Self>> {
        let entry = ibv_dereg_mr::ENTRY;
        self.counted
            .end(|region| {
                // SAFETY: the region is live and this is its one owner; on success it is not
                // used again.
                let code = unsafe { region.lib.ibv_dereg_mr(region.raw.as_ptr()) };
                if code == 0 {
                    Ok(())
                } else {
                    Err(io::Error::from_raw_os_error(code))
                }
            })
            .map_err(|(counted, why)| {
                ended(
                    entry,
                    Self {
                        counted,
                        access: PhantomData,
                    },
                    why,
                )
            })
    }

    /// The raw `ibv_mr`, never null, for calls not wrapped here. Never pass it to
    /// `ibv_dereg_mr`: drop the `Mr` instead.
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::ibv_mr {
        self.counted.raw.as_ptr()
    }

    /// The registration as an observer is told it: the address of its `ibv_mr`.
    #[must_use]
    pub fn number(&self) -> u64 {
        self.counted.raw.addr().get() as u64
    }

    /// The protection domain it is registered in.
    #[must_use]
    pub fn pd(&self) -> &Pd<W> {
        &self.counted.pd
    }

    /// The host address of the first registered byte, for a host range; `None` for a dma-buf.
    /// An address, not a slice: where the card may write, any reference to the bytes is
    /// unsound while a request is in flight.
    #[must_use]
    pub fn addr(&self) -> Option<NonNull<u8>> {
        self.counted.host
    }

    /// The address the card knows the first byte by.
    #[must_use]
    pub fn iova(&self) -> u64 {
        self.counted.iova
    }

    /// How many bytes are registered.
    #[must_use]
    pub fn len(&self) -> NonZeroU64 {
        self.counted.len
    }

    /// The key this side's own requests name the region by.
    #[must_use]
    pub fn lkey(&self) -> u32 {
        self.counted.lkey
    }

    /// The key a peer names the region by.
    #[must_use]
    pub fn rkey(&self) -> u32 {
        self.counted.rkey
    }

    /// The process that registered it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// Asks the card to fault in, or map, pages of an on-demand registration ahead of use
    /// (`ibv_advise_mr`): `PREFETCH` for reading, `PREFETCH_WRITE` for writing,
    /// `PREFETCH_NO_FAULT` to map only what is present. Each range is `(offset, len)` inside
    /// the registration; `flags` is `0` (asynchronous) or `1` (`IB_UVERBS_ADVISE_MR_FLAG_FLUSH`:
    /// done when the call returns).
    ///
    /// A range whose pages were unmapped since the registration is the kernel's to refuse:
    /// `EFAULT` with the flush flag (seen on mlx5).
    ///
    /// # Errors
    ///
    /// Before any call: `EINVAL` for no range, more than `u32::MAX` of them, a range of no
    /// bytes, longer than `u32::MAX`, or outside the registration, or a dma-buf registration;
    /// `EPERM` in a process that did not register it. Then the provider's answer:
    /// `EOPNOTSUPP` for a registration that is not on demand, or a provider without the advice.
    ///
    /// # Safety
    ///
    /// `ops` was read (`resolve_for`) for this registration's context: the provider's slot
    /// reads the protection domain as its own provider's structure.
    pub unsafe fn advise<L: Binds<advise_mr>>(
        &self,
        ops: &Bound<W, L>,
        advice: abi::ibv_advise_mr_advice,
        flags: u32,
        ranges: &[(u64, u64)],
    ) -> io::Result<()> {
        let registered = &*self.counted;
        if !self.counted.creator().is_current(ops.world()) {
            return Err(forked());
        }
        let len = registered.len.get();
        let inside = |&(offset, length): &(u64, u64)| {
            length > 0
                && u32::try_from(length).is_ok()
                && offset.checked_add(length).is_some_and(|end| end <= len)
        };
        let count = u32::try_from(ranges.len()).map_err(|_| invalid())?;
        if registered.host.is_none() || count == 0 || !ranges.iter().all(inside) {
            return Err(invalid());
        }
        let mut sges: Vec<abi::ibv_sge> = ranges
            .iter()
            .map(|&(offset, length)| abi::ibv_sge {
                addr: registered.iova + offset,
                length: u32::try_from(length).unwrap_or(u32::MAX),
                lkey: registered.lkey,
            })
            .collect();
        let pd = registered.pd.as_non_null().as_ptr();
        // SAFETY: the domain is live (the registration holds a count of it) and of the context
        // `ops` was read for (the caller's promise); every range was checked to
        // lie inside this registration of that domain; the list is valid for `count` reads.
        let code = unsafe { ops.advise_mr(pd, advice, flags, sges.as_mut_ptr(), count) };
        if code == 0 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(code))
        }
    }
}

impl<W: World, A: Granted> fmt::Debug for Mr<W, A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mr")
            .field("iova", &self.counted.iova)
            .field("len", &self.counted.len)
            .field("lkey", &self.counted.lkey)
            .field("rkey", &self.counted.rkey)
            .finish_non_exhaustive()
    }
}

fn unsupported() -> io::Error {
    io::Error::from_raw_os_error(EOPNOTSUPP.get())
}

#[cfg(test)]
mod tests {
    use core::ptr::NonNull;

    use super::{Granted, OPTIONAL, Range, ReadOnly, ReadWrite};
    use crate::abi::ibv_access_flags as flags;

    #[test]
    fn a_read_only_registration_refuses_every_flag_that_lets_the_card_write() {
        assert_eq!(ReadWrite::REFUSED, flags::empty());
        for write in [
            flags::LOCAL_WRITE,
            flags::REMOTE_WRITE,
            flags::REMOTE_ATOMIC,
        ] {
            assert!(ReadOnly::REFUSED.contains(write));
        }
        assert!(!ReadOnly::REFUSED.contains(flags::REMOTE_READ));
        assert_eq!(
            flags::RELAXED_ORDERING.bits() & OPTIONAL,
            flags::RELAXED_ORDERING.bits()
        );
        assert_eq!(flags::ON_DEMAND.bits() & OPTIONAL, 0);
    }

    #[test]
    fn a_range_says_its_length() {
        let host = Range::Host {
            addr: NonNull::dangling(),
            len: 0,
        };
        assert!(host.is_empty());
        let words = [0_u64; 4];
        let host = Range::Host {
            addr: NonNull::from(&words).cast(),
            len: size_of_val(&words),
        };
        assert_eq!(host.len(), 32);
    }
}
