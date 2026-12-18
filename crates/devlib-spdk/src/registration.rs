//! Memory of the program's own, registered with the env layer for commands: [`Registration`].

use core::ffi::c_void;
use core::fmt;
use core::num::NonZeroUsize;
use core::ptr::{NonNull, null_mut};
use core::sync::atomic::{AtomicBool, Ordering};
use std::io;
use std::sync::Arc;

use devlib::EndRefusal;
use devlib::errno::{EBUSY, EEXIST, EFAULT, EINVAL};
use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use devlib_dpdk::{IovaShare, Overlaps, ShareError, Unmapper, abi as dpdk};
use worldports::{Call, Os, World};

use crate::abi::SPDK_VTOPHYS_ERROR;
use crate::catalogue::{
    Bound, spdk_iommu_is_enabled, spdk_mem_register, spdk_mem_unregister, spdk_vtophys,
};
use crate::env::Env;
use crate::error::{CreateError, DestroyError, ended, forked};
use crate::huge::{NotHuge, huge_backed};

/// The granule of a registration: the address and the length are whole multiples of it.
///
/// SPDK's `env.h` asks that a registered range "map to pinned huge pages (2MB or greater)", and
/// with no IOMMU it records one physical address per 2 MiB (the first 4 KiB page's), trusting
/// the rest to follow. A range off that grid is refused here, before the library is called,
/// since the library takes some such ranges in some modes and translates them wrong in others.
pub const GRANULE: usize = 2 << 20;

/// What to register: `len` bytes from `at`.
#[derive(Clone, Copy, Debug)]
pub struct RegistrationSpec {
    /// The first byte, on a [`GRANULE`] boundary.
    pub at: NonNull<u8>,
    /// How many bytes, a whole number of [`GRANULE`]s, at least one.
    pub len: usize,
}

/// Why a [`Registration`] was not made. The spec comes back in each.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RegisterError {
    /// The address or the length is not a whole multiple of [`GRANULE`], or the length is
    /// zero: refused before any call.
    #[error("a registration is whole 2 MiB pages: {at:#x} + {len:#x} is not")]
    Unaligned {
        /// The spec, as given.
        spec: RegistrationSpec,
        /// Its address, for the message.
        at: usize,
        /// Its length, for the message.
        len: usize,
    },
    /// The library's refusal (`EBUSY` for a range already registered, `ENOMEM`), or `EPERM`
    /// in a forked child, where no call is made.
    #[error(transparent)]
    Refused(#[from] CreateError<RegistrationSpec>),
    /// The range overlaps one the EAL's VFIO container has mapped (a device mapping of
    /// devlib-dpdk's, or another registration) without being it: refused before any call.
    /// A range mapped whole once is shared by every reach of exactly it.
    #[error("{source}")]
    Overlaps {
        /// The spec, as given.
        spec: RegistrationSpec,
        /// The mapped range it overlaps.
        source: Overlaps,
    },
    /// With no IOMMU between the devices and memory (physical-address mode), a page of the
    /// range is not of huge pages of 2 MiB or more (asked of the kernel with `PROCMAP_QUERY`),
    /// or the range is not wholly mapped: refused before any call. SPDK
    /// records one physical address per 2 MiB and trusts the other 511 pages to follow it,
    /// which only a huge page makes true. Hugetlb pages (`MAP_HUGETLB`, hugetlbfs) of 2 MiB or
    /// 1 GiB pass, and device-dax mappings of 2 MiB or more; a transparent huge page reports
    /// 4 KiB and is refused, since the kernel may split or move it.
    #[error(
        "with no IOMMU a registration is of huge pages: the page at {page:#x} is {}",
        page_size.map_or_else(|| "not mapped".to_owned(), |size| format!("{size} bytes"))
    )]
    NotHugePage {
        /// The spec, as given.
        spec: RegistrationSpec,
        /// The first address of the range not on a huge page.
        page: usize,
        /// The size of the page there; `None` where nothing is mapped.
        page_size: Option<usize>,
    },
    /// With no IOMMU between the devices and memory, the kernel could not be asked for the
    /// range's page sizes (a sandbox without `/proc`): refused before any call.
    #[error("with no IOMMU a registration is of huge pages, and the kernel did not say: {source}")]
    PagesUnread {
        /// The spec, as given.
        spec: RegistrationSpec,
        /// The question's failure.
        source: io::Error,
    },
    /// The library took the range but holds no device address for the 2 MiB page at `page`,
    /// so a command naming it would fail (a page whose physical address the process may not
    /// read, say). `spdk_mem_register` answers 0 for such a range; the registration is ended
    /// again through the range's record: at once, counted, where it is the range's only reach,
    /// and otherwise at the range's last release. Until then the range is still registered,
    /// and a new registration of it is refused `EBUSY` by the library.
    #[error("the env layer holds no device address for the 2 MiB page at {page:#x}")]
    Untranslated {
        /// The spec, as given.
        spec: RegistrationSpec,
        /// The first page without a device address.
        page: usize,
    },
}

impl RegisterError {
    /// The spec that was asked for.
    #[must_use]
    pub fn into_spec(self) -> RegistrationSpec {
        match self {
            Self::Unaligned { spec, .. } => spec,
            Self::Refused(e) => e.into_spec(),
            Self::Untranslated { spec, .. }
            | Self::Overlaps { spec, .. }
            | Self::NotHugePage { spec, .. }
            | Self::PagesUnread { spec, .. } => spec,
        }
    }

    /// The spec, and why: `EINVAL` for one not of whole pages or not of huge pages, `EFAULT` for
    /// one untranslated, `EEXIST` for an overlap, the question's own error where the page sizes
    /// could not be asked.
    #[must_use]
    pub fn into_parts(self) -> (RegistrationSpec, io::Error) {
        match self {
            Self::Unaligned { spec, .. } | Self::NotHugePage { spec, .. } => {
                (spec, io::Error::from_raw_os_error(EINVAL.get()))
            }
            Self::Refused(e) => e.into_parts(),
            Self::Untranslated { spec, .. } => (spec, io::Error::from_raw_os_error(EFAULT.get())),
            Self::Overlaps { spec, .. } => (spec, io::Error::from_raw_os_error(EEXIST.get())),
            Self::PagesUnread { spec, source } => (spec, source),
        }
    }
}

/// Refuses a range not wholly of huge pages, as the kernel tells.
fn on_huge_pages<W: World>(world: &W, spec: RegistrationSpec) -> Result<(), RegisterError> {
    let area = |address| {
        let area = world.os().procmap_query(address)?;
        Ok(area.map(|area| (area.range.end, area.page_size)))
    };
    huge_backed(spec.at.as_ptr().addr(), spec.len, area).map_err(|why| match why {
        NotHuge::Page(page, page_size) => RegisterError::NotHugePage {
            spec,
            page,
            page_size,
        },
        NotHuge::Unread(source) => RegisterError::PagesUnread { spec, source },
    })
}

/// The range a [`Registration`] counts, with the count it holds of the env layer.
struct Registered<W: World> {
    at: NonNull<u8>,
    len: usize,
    /// Unregistered already, by [`Registration::unregister`]: the last count calls nothing.
    ended: AtomicBool,
    unregister: Bound<W, One<spdk_mem_unregister>>,
    place: Place<W>,
}

/// A registration's place in its env layer: the count it holds, and the range it recorded there.
/// Dropped once SPDK has the range no more; a registration whose unregister failed keeps it.
struct Place<W: World> {
    env: Env<W>,
    /// The range's first byte, where the layer runs over the program's own EAL.
    recorded: Option<usize>,
}

impl<W: World> Drop for Place<W> {
    fn drop(&mut self) {
        if let Some(at) = self.recorded {
            self.env.range_ended(at);
        }
    }
}

// SAFETY: the range is memory of the process, not of a thread; `Registered` is reached only
// through its `Counted`, which reads the address and the length and unregisters once.
unsafe impl<W: World> Send for Registered<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Registered<W> {}

impl<W: World> Undo for Registered<W> {
    const WHAT: &str = "SPDK memory registration";
    type World = W;
    fn world(&self) -> &W {
        self.unregister.world()
    }
    fn undo(&mut self) -> Undone {
        if self.ended.load(Ordering::Relaxed) {
            return Undone::Done;
        }
        // SAFETY: the range is registered, whole, and the last count is going: no command of
        // this program names it, by `new`'s contract.
        let code = unsafe {
            self.unregister
                .always()
                .spdk_mem_unregister(self.at.as_ptr().cast::<c_void>(), self.len)
        };
        Undone::by_code(code)
    }
}

/// A registration's count, left with its range's record in the EAL. SPDK's unregister ignores
/// the container's answer to its unmap, so a range another reach unmapped first is no matter.
struct Kept<W: World> {
    _held: Counted<Registered<W>>,
}

impl<W: World> Unmapper for Kept<W> {
    /// SPDK's unmap goes through the container's descriptor itself and drops the range from
    /// SPDK's list whatever the kernel answers: it runs after DPDK's, whose record of a user map
    /// is deleted only by an unmap the kernel still holds. SPDK also unmaps the whole list when
    /// its last PCI device leaves, which the env layer keeps off a shared range.
    fn after_others(&self) -> bool {
        true
    }
}

/// A range of the program's own memory, registered with the env layer so that a command may
/// name it: owned and counted, unregistered when its last count is dropped.
///
/// It holds a count of its [`Env`], so the env layer is not finished under it. The range is
/// whole [`GRANULE`]s (2 MiB), on that grid: anything else is refused, typed
/// ([`RegisterError::Unaligned`]), before the library is called. A second registration of a
/// range the env layer has answers `EBUSY`. `Clone` adds a count. A drop in a forked child
/// calls nothing.
///
/// Over the program's own EAL ([`Env::over`]) the range's map in the EAL's VFIO container is
/// shared with every other reach of it (devlib-dpdk's `DmaMap` of the same pages): one that
/// overlaps a mapped range without being it is refused ([`RegisterError::Overlaps`]), and the
/// unregister, whose unmap would take the range from the other reach too, waits until the
/// range's other reaches are gone.
///
/// SPDK maps registered ranges for its own PCI devices only: it maps them all when the first
/// arrives and unmaps them all when the last leaves. Neither may come under a shared range, so
/// what a program may do depends on the order it works in:
///
/// - **A range shared while no [`Controller`](crate::Controller) on the PCI bus is attached keeps
///   the first one out** ([`AttachError::RangeShared`](crate::AttachError::RangeShared)) until
///   both of its reaches are gone: the `Registration`, and the `DmaMap`. A program that uses a
///   drive attaches it first. One that reaches its storage over a fabric has nothing to do.
/// - The last controller's detach waits for the shared registrations, so ending one may detach
///   it, waiting for its shutdown.
/// - While the first controller attaches, or the last one's detach runs, no range is shared anew:
///   devlib-dpdk's `dma_map` of a registered one is refused (`MapError::Closed`), and the
///   registration of one the port maps answers `EBUSY`. Try again once it is over.
///
/// A controller attached through the raw rows is not counted: it is not refused, and what it does
/// to a shared range is its program's to prevent.
pub struct Registration<W: World> {
    // The registration's count, dropped before the share: the share's release may drop the
    // last.
    counted: Counted<Registered<W>>,
    share: Option<Arc<IovaShare<W>>>,
}

impl<W: World> Registration<W> {
    /// Registers `spec`'s range, holding a count of `env`.
    ///
    /// # Errors
    ///
    /// [`RegisterError::Unaligned`] for a range off the 2 MiB grid; [`RegisterError::Refused`]:
    /// `EPERM` in a process that did not start the env layer, before any call, or the library's
    /// negated errno; [`RegisterError::NotHugePage`], before any call, for a range not wholly of
    /// huge pages where no IOMMU maps for the devices (`spdk_iommu_is_enabled` false, or an EAL in
    /// physical-address mode); [`RegisterError::Overlaps`];
    /// [`RegisterError::Untranslated`] for a range the library took but cannot give a device (each
    /// 2 MiB page is asked `spdk_vtophys`), which is ended again.
    ///
    /// # Safety
    ///
    /// The range is mapped, and stays mapped and in place until the last count is dropped; and
    /// when it is, no command names memory of the range. Where no IOMMU maps for the devices,
    /// the range's physical pages do not move until the last count is dropped. devlib checks
    /// that each is a huge page (the area's page size, so hugetlb or device-dax: a transparent huge
    /// page is refused), but a hugetlb page can still be migrated by the kernel (memory
    /// offlining, a contiguous allocation, `move_pages`, or `mbind` with `MPOL_MF_MOVE`):
    /// keeping those off the range's node is the caller's.
    #[track_caller]
    pub unsafe fn new<T>(
        lib: &Bound<W, T>,
        env: &Env<W>,
        spec: RegistrationSpec,
    ) -> Result<Self, RegisterError>
    where
        T: Binds<spdk_mem_register>
            + Binds<spdk_mem_unregister>
            + Binds<spdk_vtophys>
            + Binds<spdk_iommu_is_enabled>,
    {
        let (at, len) = (spec.at.as_ptr().addr(), spec.len);
        let size = NonZeroUsize::new(len);
        let Some(size) = size.filter(|_| at.is_multiple_of(GRANULE) && len.is_multiple_of(GRANULE))
        else {
            return Err(RegisterError::Unaligned { spec, at, len });
        };
        let Some(creator) = Creator::over(lib.world(), [env.creator()]) else {
            return Err(CreateError {
                entry: spdk_mem_register::ENTRY,
                spec,
                source: forked(),
            }
            .into());
        };
        // Where no IOMMU maps for the devices, a device is given physical addresses, one per
        // 2 MiB: the range must be of huge pages, which the kernel tells (cold path).
        // SAFETY: a plain query.
        let iommu = unsafe { lib.spdk_iommu_is_enabled() };
        let physical = env
            .eal()
            .is_some_and(|eal| eal.iova_mode() == dpdk::rte_iova_mode::PA);
        if !iommu || physical {
            on_huge_pages(lib.world(), spec)?;
        }
        let refused = |source| CreateError {
            entry: spdk_mem_register::ENTRY,
            spec,
            source,
        };
        let share = match env.share(spec.at.as_ptr(), size) {
            Ok(share) => share,
            Err(ShareError::Overlaps(source)) => {
                return Err(RegisterError::Overlaps { spec, source });
            }
            Err(ShareError::Forked) => return Err(refused(forked()).into()),
            // A range whose last reach is ending it (`ShareError::Ending`), or that another
            // library has while a controller comes or goes (`Shared`, `Closed`): for a moment.
            Err(_) => {
                return Err(refused(io::Error::from_raw_os_error(EBUSY.get())).into());
            }
        };
        let place = Place {
            env: env.clone(),
            recorded: share.is_some().then_some(at),
        };
        // SAFETY: the range is on the grid, mapped and pinned, by this function's contract.
        let code = unsafe { lib.spdk_mem_register(spec.at.as_ptr().cast::<c_void>(), len) };
        if code != 0 {
            return Err(refused(io::Error::from_raw_os_error(code.saturating_neg())).into());
        }
        // The library answers 0 for a range its translation refused (its notify's failure is
        // only logged): each page is asked for its device address.
        let untranslated = (at..at + len).step_by(GRANULE).find(|&page| {
            // SAFETY: the page is registered; `size` is null.
            let iova = unsafe {
                lib.spdk_vtophys(
                    spec.at.as_ptr().with_addr(page).cast_const().cast(),
                    null_mut(),
                )
            };
            iova == SPDK_VTOPHYS_ERROR
        });
        let counted = Counted::with_creator(
            Registered {
                at: spec.at,
                len,
                ended: AtomicBool::new(false),
                unregister: lib.only::<spdk_mem_unregister>(),
                place,
            },
            creator,
        );
        if let Some(share) = &share {
            share.keep(Kept {
                _held: counted.clone(),
            });
        }
        if let Some(page) = untranslated {
            // Ended through the record like any registration: the unregister runs at the
            // range's last release, and a failure of it is counted, not lost.
            drop(counted);
            drop(share);
            return Err(RegisterError::Untranslated { spec, page });
        }
        Ok(Self {
            counted,
            share: share.map(Arc::new),
        })
    }

    /// The range's first byte.
    #[must_use]
    pub fn as_ptr(&self) -> NonNull<u8> {
        self.counted.at
    }

    /// How many bytes are registered.
    #[must_use]
    pub fn len(&self) -> usize {
        self.counted.len
    }

    /// Whether nothing is registered: never, for a registration that was made.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.counted.len == 0
    }

    /// The env layer the range is registered with.
    #[must_use]
    pub fn env(&self) -> &Env<W> {
        &self.counted.place.env
    }

    /// How many counts the program holds, this one included (the count left with the range's
    /// record in the EAL is not one of them).
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts() - usize::from(self.share.is_some())
    }

    /// How many reaches share the range's map in the EAL's container, this one included: 1
    /// alone, more while devlib-dpdk maps the same pages; 1 when SPDK started the EAL itself.
    #[must_use]
    pub fn sharers(&self) -> usize {
        self.share.as_ref().map_or(1, |s| s.sharers())
    }

    /// The process that registered it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// Unregisters the range now.
    ///
    /// # Errors
    ///
    /// `EBUSY` while another count is held, while another reach shares the range's map (its
    /// unmap would take the range from that reach too), or while another reach that is gone
    /// left its count with the range's record (a dropped `DmaMap`: DPDK's unmap must run before
    /// SPDK's, or DPDK keeps its record of the map for good; drop the registration instead, and
    /// the record runs both in that order); `EPERM` in a forked child, where no call is made,
    /// or the library's negated errno. The registration comes back in the error.
    #[track_caller]
    pub fn unregister(self) -> Result<(), DestroyError<Self>> {
        let entry = spdk_mem_unregister::ENTRY;
        let Self { counted, share } = self;
        let Some(share) = share else {
            return counted
                .end(|held| held.unregister_now())
                .map_err(|(counted, why)| {
                    ended(
                        entry,
                        Self {
                            counted,
                            share: None,
                        },
                        why,
                    )
                });
        };
        let refuse = |counted, share, why| {
            ended(
                entry,
                Self {
                    counted,
                    share: Some(share),
                },
                why,
            )
        };
        if !counted.creator().is_current(counted.unregister.world()) {
            return Err(refuse(counted, share, EndRefusal::Forked));
        }
        // Another handle, or another count, of this registration holds it (the record keeps
        // one).
        if counted.counts() > 2 {
            return Err(refuse(counted, share, EndRefusal::Shared));
        }
        let share = match Arc::try_unwrap(share) {
            Ok(share) => share,
            Err(share) => return Err(refuse(counted, share, EndRefusal::Shared)),
        };
        // The range's only reach, none parked: SPDK unregisters (and unmaps) while its own kept
        // count is still with the record, and only then is the record released. A failure
        // leaves the record as it was.
        match share.end_alone(|| counted.unregister_now()) {
            Ok(()) => {
                counted.ended.store(true, Ordering::Relaxed);
                drop(counted);
                Ok(())
            }
            Err((share, why)) => {
                let why = why.map_or(EndRefusal::Shared, EndRefusal::Failed);
                Err(refuse(counted, Arc::new(share), why))
            }
        }
    }
}

impl<W: World> Registered<W> {
    /// Unregisters the range: the explicit end, made once.
    fn unregister_now(&self) -> io::Result<()> {
        // SAFETY: the range is registered, whole; this is the last count the program holds,
        // and no command names the range, by `new`'s contract.
        let code = unsafe {
            self.unregister
                .spdk_mem_unregister(self.at.as_ptr().cast::<c_void>(), self.len)
        };
        if code == 0 {
            self.ended.store(true, Ordering::Relaxed);
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(code.saturating_neg()))
        }
    }
}

impl<W: World> Clone for Registration<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
            share: self.share.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Registration<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registration")
            .field("at", &self.counted.at)
            .field("len", &self.len())
            .field("counts", &self.counts())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use core::ptr::NonNull;

    use devlib::errno::EACCES;
    use worldports::{MapFlags, Mapping, Os, Prot, Verdict, World};
    use worldports_host::{Host, Observer, TypedCall, observed};

    use super::{GRANULE, RegisterError, RegistrationSpec, on_huge_pages};

    /// A sandbox without `/proc`: the kernel cannot be asked.
    #[derive(Clone)]
    struct NoFiles;

    impl Observer for NoFiles {
        fn enter(&self, call: &TypedCall<'_>) -> Verdict {
            if call.entry() == "os.procmap_query" {
                call.refusal("EACCES")
            } else {
                Verdict::Run
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri has no such kernel call")]
    fn the_kernel_says_which_memory_is_of_huge_pages() {
        let map = |flags| Host.os().mmap_anon(2 * GRANULE, Prot::READ_WRITE, flags);
        let check = |at: *mut u8| {
            let at = at.map_addr(|at| at.next_multiple_of(GRANULE));
            let at = NonNull::new(at).expect("mapped");
            on_huge_pages(&Host, RegistrationSpec { at, len: GRANULE })
        };
        let plain = map(MapFlags::PRIVATE).expect("plain memory");
        let refused = check(plain.as_ptr()).expect_err("plain pages");
        let RegisterError::NotHugePage { page_size, .. } = refused else {
            panic!("{refused}");
        };
        assert_eq!(page_size, Some(Host.os().page_size().get()));
        // The machine may have no huge page free.
        if let Ok(huge) = map(MapFlags::PRIVATE | MapFlags::HUGETLB) {
            check(huge.as_ptr()).expect("huge pages");
        }
    }

    #[test]
    fn page_sizes_that_cannot_be_read_refuse_the_range_typed() {
        let spec = RegistrationSpec {
            at: NonNull::without_provenance(GRANULE.try_into().unwrap()),
            len: GRANULE,
        };
        let refused = on_huge_pages(&observed! { observer: NoFiles }, spec)
            .expect_err("not taken for huge pages, nor for pages that are not");
        assert!(
            matches!(refused, RegisterError::PagesUnread { .. }),
            "{refused}"
        );
        let (back, why) = refused.into_parts();
        assert_eq!(
            (back.at, back.len, why.raw_os_error()),
            (spec.at, GRANULE, Some(EACCES.get()))
        );
    }
}
