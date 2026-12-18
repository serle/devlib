//! Memory of the program's own, told to DPDK: [`External`] (`rte_extmem_register`), a device's
//! mapping of it, [`DmaMap`] (`rte_dev_dma_map`), and the pool placed in it
//! ([`Mempool::over`](crate::Mempool::over)).
//!
//! Each holds a count of what it needs: a device mapping and a pool hold the registration,
//! which holds the program's mapping and the [`Eal`], so the pages stay mapped and registered
//! until the last of them goes, whatever order they are dropped in.

use core::ffi::{CStr, c_int, c_void};
use core::fmt;
use core::num::NonZeroUsize;
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicBool, Ordering};
use std::io;
use std::sync::Arc;

use devlib::errno::{EBUSY, EEXIST, EINVAL, EOPNOTSUPP, EPERM};
use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, Mapped, World};

use crate::abi;
use crate::catalogue::{
    Bound, rte_dev_dma_map, rte_dev_dma_unmap, rte_eth_dev_info_get, rte_extmem_register,
    rte_extmem_unregister, rte_mempool_free, rte_mempool_in_use_count,
    rte_pktmbuf_pool_create_extbuf,
};
use crate::codes::errno;
use crate::eal::{Eal, IovaShare};
use crate::error::CreateError;
use crate::iova::{Overlaps, ShareError, Unmapper};
use crate::mempool::{Mempool, Pool};
use crate::port::Port;

/// The reason `rte_errno` holds, as an error.
fn rte_error<W: World>(world: &W) -> io::Error {
    match errno(world) {
        Ok(code) => io::Error::from_raw_os_error(code),
        Err(unread) => io::Error::other(unread),
    }
}

/// The registration an [`External`] counts.
pub(crate) struct Registered<W: World, M> {
    mapping: M,
    page: usize,
    unregister: Bound<W, One<rte_extmem_unregister>>,
    /// Held so the environment is not cleaned up while DPDK knows the pages.
    eal: Eal<W>,
}

impl<W: World, M: Mapped> Registered<W, M> {
    fn start(&self) -> *mut c_void {
        self.mapping.as_ptr().cast()
    }
}

// SAFETY: the registration is DPDK's record of an address range, which any thread may undo;
// the mapping is `Send + Sync`.
unsafe impl<W: World, M: Mapped + Send + Sync> Send for Registered<W, M> {}
// SAFETY: `&Registered` reads only the range.
unsafe impl<W: World, M: Mapped + Send + Sync> Sync for Registered<W, M> {}

impl<W: World, M: Mapped> Undo for Registered<W, M> {
    const WHAT: &str = "DPDK external memory";
    type World = W;
    fn world(&self) -> &W {
        self.unregister.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the last count is going: no device mapping and no pool of the range is left,
        // each holding a count; the range is the one registered.
        let answer = unsafe {
            self.unregister
                .always()
                .rte_extmem_unregister(self.start(), self.mapping.len())
        };
        // Refused, it is still registered: the mapping is kept, so DPDK's record names live pages.
        Undone::by_code(answer)
    }
}

/// Memory of the program's own, registered with DPDK (`rte_extmem_register`): owned and
/// counted.
///
/// It takes the mapping by value (any [`Mapped`]: a part's own mapping, or a share of a block)
/// and keeps it while any count lives; the last count unregisters the range, then drops the
/// mapping. A [`DmaMap`] and a pool placed in it ([`Mempool::over`](crate::Mempool::over)) hold
/// a count, so the range is never unregistered under them. `Clone` adds a count. It holds a
/// count of its [`Eal`].
///
/// | IOVA mode | What a device is given |
/// |---|---|
/// | `VA` | the virtual address: no table is given to DPDK |
/// | `PA` | refused, `ENOTSUP`, before any call: physical addresses are the pinning layer's to tell |
pub struct External<W: World, M: Mapped + Send + Sync + 'static> {
    counted: Counted<Registered<W, M>>,
}

impl<W: World, M: Mapped + Send + Sync + 'static> External<W, M> {
    /// Registers `mapping` with DPDK in pages of `page` bytes, holding a count of `eal`.
    ///
    /// # Errors
    ///
    /// `EPERM` in a process that did not start the EAL, and `ENOTSUP` in physical-address
    /// mode, both before any call. Otherwise DPDK's code from `rte_errno`: `EEXIST` for a
    /// range already registered (by another owner, or by SPDK on the same pages), `EINVAL` for
    /// a range or page size not aligned, `ENOMEM`, `ENOSPC`. The mapping comes back in the
    /// error.
    #[track_caller]
    pub fn register<T>(
        lib: &Bound<W, T>,
        eal: &Eal<W>,
        mapping: M,
        page: usize,
    ) -> Result<Self, CreateError<M>>
    where
        T: Binds<rte_extmem_register> + Binds<rte_extmem_unregister>,
    {
        let entry = rte_extmem_register::ENTRY;
        let refuse = |spec, code: i32| CreateError {
            entry,
            spec,
            source: io::Error::from_raw_os_error(code),
        };
        let Some(creator) = Creator::over(lib.world(), [eal.creator()]) else {
            return Err(refuse(mapping, EPERM.get()));
        };
        if eal.iova_mode() != abi::rte_iova_mode::VA {
            return Err(refuse(mapping, EOPNOTSUPP.get()));
        }
        // SAFETY: the range is mapped while `mapping` lives, which is as long as the
        // registration: it is kept inside it. With no IOVA table, DPDK records the range and
        // reads nothing of it.
        let answer = unsafe {
            lib.rte_extmem_register(
                mapping.as_ptr().cast(),
                mapping.len(),
                ptr::null_mut(),
                0,
                page,
            )
        };
        if answer != 0 {
            return Err(CreateError {
                entry,
                spec: mapping,
                source: rte_error(lib.world()),
            });
        }
        Ok(Self {
            counted: Counted::with_creator(
                Registered {
                    mapping,
                    page,
                    unregister: lib.only::<rte_extmem_unregister>(),
                    eal: eal.clone(),
                },
                creator,
            ),
        })
    }

    /// Where the range starts.
    #[must_use]
    pub fn as_ptr(&self) -> *mut u8 {
        self.counted.mapping.as_ptr()
    }

    /// Its length in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.counted.mapping.len()
    }

    /// Never: a mapping has at least a page.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The address a device is given for the range's first byte: the virtual address, since
    /// a registration is made only in `VA` mode.
    #[must_use]
    pub fn iova(&self) -> u64 {
        self.as_ptr().addr() as u64
    }

    /// The page size it was registered in.
    #[must_use]
    pub fn page(&self) -> usize {
        self.counted.page
    }

    /// The environment it is registered in.
    #[must_use]
    pub fn eal(&self) -> &Eal<W> {
        &self.counted.eal
    }

    /// How many counts are held, this one included.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// The process that registered it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// A count of the registration, kept by a pool placed in it.
    pub(crate) fn hold(&self) -> Counted<Registered<W, M>> {
        self.counted.clone()
    }

    /// Maps the whole range for `port`'s device (`rte_dev_dma_map`) at [`iova`](Self::iova),
    /// holding a count of the registration and of the port.
    ///
    /// Under VFIO the map pins the pages. A bus that maps nothing answers `ENOTSUP`: a
    /// bifurcated driver (mlx5) registers memory itself.
    ///
    /// # Errors
    ///
    /// `EPERM` in a process that did not register it or start the port, and `EINVAL` for an
    /// empty range, before any call. The port's `rte_eth_dev_info_get` failure; then
    /// `rte_dev_dma_map`'s: `ENOTSUP`, `EINVAL`, `ENOMEM` (DPDK's 256 user maps are taken),
    /// `EEXIST` where a driver answers it; `EBUSY`, before any call, for a range whose last
    /// reach is ending its map (try again); and [`MapError::Overlaps`], before any call, for a
    /// range that overlaps one the container has mapped without being it.
    ///
    /// The range's map in the EAL's VFIO container is shared ([`Eal::share`]): a range another
    /// reach mapped already (SPDK's registration of the same pages, or this range for another
    /// port) is joined, and its unmap waits until every reach of the range is gone. DPDK over
    /// VFIO type 1 answers success for a map that is already in the container (it logs the
    /// kernel's `EEXIST`), so devlib cannot see a map made through a raw row: a program that
    /// maps a range through a raw row and also maps it here takes an [`Eal::share`] of it
    /// first and keeps its own count there.
    #[track_caller]
    pub fn dma_map<T>(&self, lib: &Bound<W, T>, port: &Port<W>) -> Result<DmaMap<W, M>, MapError>
    where
        T: Binds<rte_eth_dev_info_get> + Binds<rte_dev_dma_map> + Binds<rte_dev_dma_unmap>,
    {
        let Some(creator) = Creator::over(lib.world(), [self.creator(), port.creator()]) else {
            return Err(io::Error::from_raw_os_error(EPERM.get()).into());
        };
        let Some(len) = NonZeroUsize::new(self.len()) else {
            return Err(io::Error::from_raw_os_error(EINVAL.get()).into());
        };
        let share = match self.eal().share(self.as_ptr(), len) {
            Ok(share) => share,
            Err(ShareError::Overlaps(overlaps)) => return Err(overlaps.into()),
            Err(ShareError::Closed { at, len }) => return Err(MapError::Closed { at, len }),
            Err(ShareError::Forked) => return Err(io::Error::from_raw_os_error(EPERM.get()).into()),
            Err(ShareError::Ending { .. } | ShareError::Shared { .. }) => {
                return Err(io::Error::from_raw_os_error(EBUSY.get()).into());
            }
        };
        let mut info = abi::rte_eth_dev_info::default();
        // SAFETY: the port is started (`port` holds it) and `info` is valid for the write.
        let answer = unsafe { lib.rte_eth_dev_info_get(port.id(), &raw mut info) };
        if answer != 0 {
            return Err(io::Error::from_raw_os_error(answer.saturating_neg()).into());
        }
        // SAFETY: the device is the started port's, kept by the mapping's count of the port;
        // the range is registered, kept by its count.
        let answer = unsafe {
            lib.rte_dev_dma_map(info.device, self.as_ptr().cast(), self.iova(), self.len())
        };
        if answer < 0 {
            return Err(rte_error(lib.world()).into());
        }
        let counted = Counted::with_creator(
            Mapping {
                device: info.device,
                unmap: lib.only::<rte_dev_dma_unmap>(),
                shared: AtomicBool::new(false),
                memory: self.counted.clone(),
                port: port.clone(),
            },
            creator,
        );
        share.keep(Kept(counted.clone()));
        Ok(DmaMap {
            counted,
            share: Arc::new(share),
        })
    }
}

/// Why a device mapping ([`External::dma_map`]) was not made.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MapError {
    /// The range overlaps one the EAL's container has mapped, without being it: refused
    /// before any call.
    #[error(transparent)]
    Overlaps(#[from] Overlaps),
    /// The range's record admits no other reach for now: its library's devices are coming or
    /// going (devlib-spdk's first controller on the PCI bus attaching, or its last detaching),
    /// and the library maps or unmaps the range with them. Refused before any call: try again
    /// once that is over.
    #[error("{at:#x} + {len:#x} is closed to other reaches while its library's devices change")]
    Closed {
        /// The range's first byte.
        at: usize,
        /// Its length.
        len: usize,
    },
    /// The refusal of the process check (`EPERM`) or of DPDK.
    #[error(transparent)]
    Refused(#[from] io::Error),
}

impl MapError {
    /// The reason as an error: `EEXIST` for an overlap, `EBUSY` for a range closed for now.
    #[must_use]
    pub fn into_io(self) -> io::Error {
        match self {
            Self::Overlaps(_) => io::Error::from_raw_os_error(EEXIST.get()),
            Self::Closed { .. } => io::Error::from_raw_os_error(EBUSY.get()),
            Self::Refused(e) => e,
        }
    }
}

impl<W: World, M: Mapped + Send + Sync + 'static> Clone for External<W, M> {
    /// Adds a count: the range is unregistered when the last goes.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World, M: Mapped + Send + Sync + 'static> fmt::Debug for External<W, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("External")
            .field("at", &self.as_ptr())
            .field("len", &self.len())
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}

/// The device mapping a [`DmaMap`] counts.
struct Mapping<W: World, M: Mapped> {
    device: *mut abi::rte_device,
    unmap: Bound<W, One<rte_dev_dma_unmap>>,
    /// Set when the range had other reaches at its last release: another's unmap may have
    /// cleared it first, and DPDK's then answers an error that is no leak.
    shared: AtomicBool,
    memory: Counted<Registered<W, M>>,
    /// Held so the device is not closed under its mapping.
    port: Port<W>,
}

// SAFETY: the device pointer names DPDK's device, which any thread may unmap from.
unsafe impl<W: World, M: Mapped + Send + Sync> Send for Mapping<W, M> {}
// SAFETY: `&Mapping` reads nothing through the pointer.
unsafe impl<W: World, M: Mapped + Send + Sync> Sync for Mapping<W, M> {}

impl<W: World, M: Mapped> Undo for Mapping<W, M> {
    const WHAT: &str = "DPDK DMA mapping";
    type World = W;
    fn world(&self) -> &W {
        self.unmap.world()
    }
    fn undo(&mut self) -> Undone {
        let (at, len) = (self.memory.start(), self.memory.mapping.len());
        // SAFETY: the device is the held port's, and the range is the one mapped, still
        // registered: this value holds its count.
        let answer = unsafe {
            self.unmap
                .always()
                .rte_dev_dma_unmap(self.device, at, at.addr() as u64, len)
        };
        if answer < 0 && !self.shared.load(Ordering::Relaxed) {
            Undone::Refused(i64::from(answer))
        } else {
            Undone::Done
        }
    }
}

/// A device mapping's count, left with its range's record.
struct Kept<W: World, M: Mapped + Send + Sync + 'static>(Counted<Mapping<W, M>>);

impl<W: World, M: Mapped + Send + Sync + 'static> Unmapper for Kept<W, M> {
    fn range_shared(&self) {
        self.0.shared.store(true, Ordering::Relaxed);
    }
}

/// A device's mapping of an [`External`] range (`rte_dev_dma_map`): owned and counted.
///
/// It holds a count of the registration and of the port, so the pages stay registered and the
/// device open while it lives, and a share of the range's map in the EAL's container
/// ([`IovaShare`]): the unmap runs when the last `DmaMap` clone is gone and no other reach of the
/// range (SPDK's registration of the same pages, another port's mapping) is held. `Clone` adds a
/// count.
pub struct DmaMap<W: World, M: Mapped + Send + Sync + 'static> {
    // The mapping's count, dropped before the share: the share's release may drop the last.
    counted: Counted<Mapping<W, M>>,
    share: Arc<IovaShare<W>>,
}

impl<W: World, M: Mapped + Send + Sync + 'static> DmaMap<W, M> {
    /// The port whose device it is.
    #[must_use]
    pub fn port(&self) -> &Port<W> {
        &self.counted.port
    }

    /// How many counts the program holds, this one included (the count left with the range's
    /// record is not one of them).
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts().saturating_sub(1)
    }

    /// How many reaches share the range's map in the container, this one included.
    #[must_use]
    pub fn sharers(&self) -> usize {
        self.share.sharers()
    }
}

impl<W: World, M: Mapped + Send + Sync + 'static> Clone for DmaMap<W, M> {
    /// Adds a count: the device mapping is undone when the last goes, and the range's other
    /// reaches are gone.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
            share: Arc::clone(&self.share),
        }
    }
}

impl<W: World, M: Mapped + Send + Sync + 'static> fmt::Debug for DmaMap<W, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmaMap")
            .field("port", &self.port().id())
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}

/// A pool whose packets' buffers are in an [`External`] range, declared.
#[derive(Clone, Copy, Debug)]
pub struct ExternalPoolSpec<'a> {
    /// The pool's name, unique in the process: at most 25 bytes.
    pub name: &'a CStr,
    /// How many packets: `room`-byte buffers, all of which must fit in the range.
    pub packets: u32,
    /// How many packets each lcore keeps to itself; 0 for no caches.
    pub cache: u32,
    /// The bytes of the application's own between a packet's header and its data.
    pub private: u16,
    /// The bytes of each packet's buffer, headroom included: the range is cut in these.
    pub room: u16,
    /// The NUMA node of the pool's headers; `None` for any.
    pub node: Option<u32>,
}

impl<W: World> Mempool<W> {
    /// Creates a pool whose packets' buffers are cut from `external`'s range
    /// (`rte_pktmbuf_pool_create_extbuf`), holding a count of it, so the range stays
    /// registered and mapped until the pool is freed. The headers are DPDK's own memory; every
    /// packet carries `RTE_MBUF_F_EXTERNAL`, which a reset keeps.
    ///
    /// # Errors
    ///
    /// `EPERM` in a process that did not register the range, and `EINVAL` where `packets`
    /// buffers of `room` bytes do not fit in it, before any call. Otherwise DPDK's code:
    /// `ENOMEM`, `ENOSPC`, `EEXIST` for a name taken, `EINVAL`. The spec comes back.
    #[track_caller]
    pub fn over<'a, M, T>(
        lib: &Bound<W, T>,
        external: &External<W, M>,
        spec: ExternalPoolSpec<'a>,
    ) -> Result<Self, CreateError<ExternalPoolSpec<'a>>>
    where
        M: Mapped + Send + Sync + 'static,
        T: Binds<rte_pktmbuf_pool_create_extbuf>
            + Binds<rte_mempool_free>
            + Binds<rte_mempool_in_use_count>,
    {
        let entry = rte_pktmbuf_pool_create_extbuf::ENTRY;
        let refuse = |spec, code: i32| CreateError {
            entry,
            spec,
            source: io::Error::from_raw_os_error(code),
        };
        let eal = external.eal();
        let Some(creator) = Creator::over(lib.world(), [external.creator(), eal.creator()]) else {
            return Err(refuse(spec, EPERM.get()));
        };
        let needed = (spec.packets as usize).checked_mul(usize::from(spec.room));
        if spec.room == 0 || needed.is_none_or(|n| n > external.len()) {
            return Err(refuse(spec, EINVAL.get()));
        }
        let node = spec
            .node
            .map_or(-1, |node| c_int::try_from(node).unwrap_or(c_int::MAX));
        let area = abi::rte_pktmbuf_extmem {
            buf_ptr: external.as_ptr().cast(),
            buf_iova: external.iova(),
            buf_len: external.len(),
            elt_size: spec.room,
        };
        // SAFETY: the EAL is started (the registration holds it); the range is registered and
        // stays so while the pool lives (it holds a count); the buffers fit in it (checked);
        // the name is a C string for the call, which DPDK copies.
        let raw = unsafe {
            lib.rte_pktmbuf_pool_create_extbuf(
                spec.name.as_ptr(),
                spec.packets,
                spec.cache,
                spec.private,
                spec.room,
                node,
                &raw const area,
                1,
            )
        };
        let Some(raw) = NonNull::new(raw) else {
            return Err(CreateError {
                entry,
                spec,
                source: rte_error(lib.world()),
            });
        };
        Ok(Self {
            counted: Counted::with_creator(
                Pool {
                    raw,
                    eal: eal.clone(),
                    free: lib.only::<rte_mempool_free>(),
                    in_use: lib.only::<rte_mempool_in_use_count>(),
                    buffers: Some(Box::new(external.hold())),
                },
                creator,
            ),
        })
    }
}
