//! A memory domain of the program's own, with a typed translation: [`MemoryDomain`], answering
//! through a [`Translate`] what SPDK's RDMA transport asks of each buffer in it.

use core::ffi::{CStr, c_int, c_void};
use core::fmt;
use core::marker::PhantomData;
use core::ptr::{self, NonNull};
use std::io;
use std::sync::PoisonError;

use devlib::errno::{EBUSY, EINVAL, ENXIO, EPERM};
use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{
    Bound, spdk_memory_domain_create, spdk_memory_domain_destroy, spdk_memory_domain_get_context,
    spdk_memory_domain_get_dma_device_type, spdk_memory_domain_set_translation,
    spdk_nvme_ctrlr_get_admin_qp_failure_reason, spdk_nvme_ctrlr_get_memory_domains,
    spdk_nvme_ctrlr_is_failed,
};
use crate::controller::Controller;
use crate::error::CreateError;
use crate::resets::Resets;

/// A range of a domain as the device reaches it: the address the device knows its first byte
/// by, and the keys of the registration that covers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Translation {
    /// The address the device knows the first byte by.
    pub iova: u64,
    /// The local key.
    pub lkey: u32,
    /// The remote key.
    pub rkey: u32,
}

/// What answers a [`MemoryDomain`]'s translations: the ranges the program registered, each
/// with the address and keys the device reaches it by.
///
/// It runs on the thread that submits the I/O, inside the library's call; it must not unwind
/// (an unwind out of the callback aborts) and must not call into SPDK.
///
/// # Safety
///
/// What it answers is where the device reads and writes: SPDK's RDMA transport posts the I/O
/// with the iova and keys given. An answer names a registration of the domain's protection
/// domain that covers the `len` bytes from the address asked, and only memory the program has
/// lent to the I/O for its life, which the device may read and write until the I/O completes.
pub unsafe trait Translate: Send + Sync + 'static {
    /// The range of `len` bytes at `addr` as the device reaches it, or `None` where no range
    /// the program registered covers all of it: the library is answered `-EINVAL`.
    fn translate(&self, addr: NonNull<u8>, len: usize) -> Option<Translation>;
}

/// The domain a [`MemoryDomain`] counts, with the translator SPDK calls.
struct Made<W: World, X> {
    raw: NonNull<abi::spdk_memory_domain>,
    /// The protection domain it was made over: compared, never read through.
    pd: NonNull<c_void>,
    destroy: Bound<W, One<spdk_memory_domain_destroy>>,
    /// Boxed so its address, which every translation is asked with, holds still; dropped only
    /// after the domain is destroyed, and kept for good if the destroy is leaked.
    translator: Box<X>,
}

// SAFETY: SPDK's domains may be used from any thread; the translator is `Send + Sync`.
unsafe impl<W: World, X: Translate> Send for Made<W, X> {}
// SAFETY: as above: `&Made` reads its own fields, and the translator is `Sync`.
unsafe impl<W: World, X: Translate> Sync for Made<W, X> {}

impl<W: World, X: Translate> Undo for Made<W, X> {
    const WHAT: &str = "spdk_memory_domain";
    type World = W;
    fn world(&self) -> &W {
        self.destroy.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the domain is live and its last count is going: no controller, bdev or
        // channel holds it (`MemoryDomain::new`'s contract).
        unsafe {
            self.destroy
                .always()
                .spdk_memory_domain_destroy(self.raw.as_ptr())
        };
        Undone::Done
    }
}

/// An RDMA memory domain of the program's own, owned and counted, whose translation is a
/// [`Translate`] it holds: destroyed by its last count, and the translator dropped after.
///
/// SPDK's RDMA transport asks the domain's translation for each buffer of an I/O submitted
/// with the domain (`spdk_nvme_ns_cmd_ext_io_opts`'s `memory_domain`), passing the I/O's
/// `memory_domain_ctx`: give it [`context`](Self::context). The answer is one range (its iova)
/// and the keys; a range the translator does not know is refused `-EINVAL`, and the I/O with
/// it.
///
/// - `Clone` adds a count. In a process that did not make it a drop calls nothing.
pub struct MemoryDomain<W: World, X: Translate> {
    counted: Counted<Made<W, X>>,
}

/// The RDMA memory domain a controller's transport posts its I/O in.
///
/// From [`Controller::rdma_domain`]: its protection domain is the one a [`MemoryDomain`] for
/// the controller's I/O is made over, and its memory registered in. The domain pointer is
/// good until the controller's next reset or failure, and no longer: SPDK lets go of the
/// transport's domain when it disconnects the admin queue. The protection domain is the RDMA
/// device's, counted by SPDK and freed only when the device is removed: it outlives resets,
/// and a [`MemoryDomain`] made over it serves the controller across them. devlib never reads
/// through either; a [`MemoryDomain`] over a protection domain the transport no longer posts
/// in (a device removed, or a reconnect through another device) is refused at the submit,
/// typed (`-ESTALE`).
#[derive(Clone, Copy, Debug)]
pub struct RdmaDomain<'c> {
    raw: NonNull<abi::spdk_memory_domain>,
    pd: NonNull<c_void>,
    _controller: PhantomData<&'c ()>,
}

impl RdmaDomain<'_> {
    /// The transport's domain, as it was asked: a pointer only, good until the controller's
    /// next reset or failure.
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::spdk_memory_domain {
        self.raw.as_ptr()
    }

    /// The protection domain (`struct ibv_pd *`) the transport posts in: a [`MemoryDomain`]'s
    /// `pd`, and where its translator's memory is registered. A pointer only, as
    /// [`as_ptr`](Self::as_ptr).
    #[must_use]
    pub fn pd(&self) -> NonNull<c_void> {
        self.pd
    }
}

/// What a controller's transport answered, asked at a reset generation (the epoch, and the
/// resets started) under the admin queue's hold with the controller not failed.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Asked {
    generation: (u64, u64),
    rdma: Option<(NonNull<abi::spdk_memory_domain>, NonNull<c_void>)>,
}

// SAFETY: two addresses of the driver's, never read through by this crate.
unsafe impl Send for Asked {}
// SAFETY: as above.
unsafe impl Sync for Asked {}

/// The domains SPDK is asked for: its RDMA transport writes only the first, and answers 1.
const ASKED: usize = 1;

impl<W: World> Controller<W> {
    /// The RDMA memory domain the controller's transport offers, the capability an I/O with a
    /// [`MemoryDomain`] needs (`spdk_nvme_ctrlr_get_memory_domains`, then the first domain's
    /// type and context); `None` where it offers none (a drive on the PCI bus, TCP), where the
    /// controller is failed, or on a thread that holds its admin queue (an admin poll's
    /// callback).
    ///
    /// SPDK answers from the admin queue's connection, which a failure, a disconnect or a reset
    /// frees. So the transport is asked only under the admin queue's hold (no reset of this
    /// crate runs then), with the controller not failed (`spdk_nvme_ctrlr_is_failed`) and its
    /// admin queue connected (`spdk_nvme_ctrlr_get_admin_qp_failure_reason` answers `NONE`),
    /// both asked each time, and once a reset generation of this crate's; the answer is kept
    /// for that generation. In a forked child it answers `None`, before any lock. A reset made
    /// through the raw rows moves no generation: after one, the kept answer may name a domain
    /// that is gone (its pointers are only handed out, never read here), and a pair's extended
    /// submits are the program's to stop until it resets through [`reset`](Self::reset).
    #[must_use]
    pub fn rdma_domain<T: DomainRows>(&self, lib: &Bound<W, T>) -> Option<RdmaDomain<'_>> {
        let asked = self.asked(lib).ok()?;
        let (raw, pd) = asked.rdma?;
        Some(RdmaDomain {
            raw,
            pd,
            _controller: PhantomData,
        })
    }

    /// The transport's answer for the current reset generation, asked where the kept one is
    /// of another.
    ///
    /// # Errors
    ///
    /// The negated errno a submit is refused with: `-EPERM` in a forked child, `-EBUSY` on a
    /// thread that holds the admin queue, `-ENXIO` for a failed controller or one whose admin
    /// queue is disconnected.
    pub(crate) fn asked<T: DomainRows>(&self, lib: &Bound<W, T>) -> Result<Asked, i32> {
        // A parent thread may have held the admin queue at the fork: no lock is taken here.
        if !self.creator().is_current(lib.world()) {
            return Err(-EPERM.get());
        }
        let Some(admin) = self.admin() else {
            return Err(-EBUSY.get());
        };
        // SAFETY: the controller is attached while `self` lives.
        let failed = unsafe { lib.spdk_nvme_ctrlr_is_failed(self.as_ptr()) };
        // SAFETY: as above.
        let reason = unsafe { lib.spdk_nvme_ctrlr_get_admin_qp_failure_reason(self.as_ptr()) };
        // A disconnect (the raw row, or a raw reset's first half) marks no failure: the admin
        // queue's own reason tells it, and SPDK's domain is then unset.
        if failed || reason != abi::spdk_nvme_qp_failure_reason::NONE {
            return Err(-ENXIO.get());
        }
        let mut kept = self
            .asked_cell()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(asked) = *kept
            && asked.is_now(self.resets())
        {
            return Ok(asked);
        }
        // Under the hold no reset of this crate is under way: the generation is the one the
        // answer is of.
        let generation = (self.resets().read(), self.resets().started());
        let asked = Asked {
            generation,
            rdma: ask(lib, self.as_ptr()),
        };
        *kept = Some(asked);
        drop(kept);
        drop(admin);
        Ok(asked)
    }
}

/// The rows that ask a controller for its RDMA memory domain.
pub trait DomainRows:
    Binds<spdk_nvme_ctrlr_get_memory_domains>
    + Binds<spdk_memory_domain_get_dma_device_type>
    + Binds<spdk_memory_domain_get_context>
    + Binds<spdk_nvme_ctrlr_is_failed>
    + Binds<spdk_nvme_ctrlr_get_admin_qp_failure_reason>
{
}

impl<T> DomainRows for T where
    T: Binds<spdk_nvme_ctrlr_get_memory_domains>
        + Binds<spdk_memory_domain_get_dma_device_type>
        + Binds<spdk_memory_domain_get_context>
        + Binds<spdk_nvme_ctrlr_is_failed>
        + Binds<spdk_nvme_ctrlr_get_admin_qp_failure_reason>
{
}

/// Asks the transport for its RDMA domain and that domain's protection domain.
///
/// The caller holds the admin queue, and the controller is attached and not failed: its admin
/// queue's connection, which SPDK reads, is up.
fn ask<W: World, T: DomainRows>(
    lib: &Bound<W, T>,
    ctrlr: *mut abi::spdk_nvme_ctrlr,
) -> Option<(NonNull<abi::spdk_memory_domain>, NonNull<c_void>)> {
    let mut domains = [ptr::null_mut(); ASKED];
    // SAFETY: the controller is attached, its admin queue connected (this fn's contract); the
    // array holds `ASKED`.
    let offered = unsafe {
        lib.spdk_nvme_ctrlr_get_memory_domains(
            ctrlr,
            domains.as_mut_ptr(),
            c_int::try_from(ASKED).ok()?,
        )
    };
    let raw = NonNull::new(*domains.first().filter(|_| offered >= 1)?)?;
    // SAFETY: a domain the controller answered is live while its admin queue is connected.
    let kind = unsafe { lib.spdk_memory_domain_get_dma_device_type(raw.as_ptr()) };
    if kind != abi::spdk_dma_device_type::TYPE_RDMA {
        return None;
    }
    // SAFETY: as above.
    let ctx = NonNull::new(unsafe { lib.spdk_memory_domain_get_context(raw.as_ptr()) })?;
    // SAFETY: the domain's context, live while the domain is.
    let user = unsafe { ctx.as_ref() }.user_ctx;
    let rdma = NonNull::new(user.cast::<abi::spdk_memory_domain_rdma_ctx>())?;
    // SAFETY: an RDMA domain's user context is a `spdk_memory_domain_rdma_ctx`, live while the
    // domain is.
    let pd = NonNull::new(unsafe { rdma.as_ref() }.ibv_pd)?;
    Some((raw, pd))
}

impl Asked {
    /// Whether the answer is of the controller's current reset generation.
    pub(crate) fn is_now(&self, resets: &Resets) -> bool {
        self.generation == (resets.read(), resets.started())
    }

    /// The protection domain the transport posts in, where it offers an RDMA domain.
    pub(crate) fn pd(&self) -> Option<NonNull<c_void>> {
        self.rdma.map(|(_, pd)| pd)
    }
}

/// The translation SPDK calls: the context is the domain's boxed translator.
///
/// # Safety
///
/// `src_domain_ctx` is a `MemoryDomain<_, X>`'s [`context`](MemoryDomain::context), live;
/// `result` is null or valid for a read and a write of `result.size` bytes.
unsafe extern "C" fn translate<X: Translate>(
    _: *mut abi::spdk_memory_domain,
    src_domain_ctx: *mut c_void,
    dst_domain: *mut abi::spdk_memory_domain,
    _: *mut abi::spdk_memory_domain_translation_ctx,
    addr: *mut c_void,
    len: usize,
    result: *mut abi::spdk_memory_domain_translation_result,
) -> c_int {
    let refused = -EINVAL.get();
    let (Some(at), false, false) = (
        NonNull::new(addr.cast::<u8>()),
        src_domain_ctx.is_null(),
        result.is_null(),
    ) else {
        return refused;
    };
    // SAFETY: the context is the domain's translator, live while the domain is (this fn's
    // contract).
    let translator = unsafe { &*src_domain_ctx.cast::<X>() };
    // SAFETY: `result` is valid for a read of its size (this fn's contract).
    let size = unsafe { (*result).size };
    if size < size_of::<abi::spdk_memory_domain_translation_result>() {
        return refused;
    }
    let Some(found) = translator.translate(at, len) else {
        return refused;
    };
    // SAFETY: `result` is valid for a write of the whole structure (its size was checked).
    unsafe {
        result.write(abi::spdk_memory_domain_translation_result {
            size,
            iov_count: 1,
            iov: abi::iovec {
                iov_base: ptr::without_provenance_mut(usize::try_from(found.iova).unwrap_or(0)),
                iov_len: len,
            },
            iovs: ptr::null_mut(),
            dst_domain,
            rdma: abi::spdk_memory_domain_translation_result_rdma {
                lkey: found.lkey,
                rkey: found.rkey,
            },
        });
    }
    0
}

impl<W: World, X: Translate> MemoryDomain<W, X> {
    /// Makes an RDMA domain named `id` over protection domain `pd` (an `ibv_pd`), whose
    /// translation is `translator` (`spdk_memory_domain_create`, then
    /// `spdk_memory_domain_set_translation`).
    ///
    /// # Errors
    ///
    /// SPDK's failure (`ENOMEM`); `EINVAL` for a null `pd`, before any call. The translator
    /// comes back in the error.
    ///
    /// # Safety
    ///
    /// `pd` is a live protection domain of the device the domain's I/O goes to, and stays so
    /// while the domain lives. The domain is not destroyed while a controller, bdev or channel
    /// uses it: its last count is dropped after them.
    #[track_caller]
    pub unsafe fn new<T>(
        lib: &Bound<W, T>,
        pd: *mut c_void,
        id: &CStr,
        translator: X,
    ) -> Result<Self, CreateError<X>>
    where
        T: Binds<spdk_memory_domain_create>
            + Binds<spdk_memory_domain_set_translation>
            + Binds<spdk_memory_domain_destroy>,
    {
        let entry = spdk_memory_domain_create::ENTRY;
        let refuse = |spec, code: i32| CreateError {
            entry,
            spec,
            source: io::Error::from_raw_os_error(code),
        };
        let Some(pd) = NonNull::new(pd) else {
            return Err(refuse(translator, EINVAL.get()));
        };
        let Some(creator) = Creator::over(lib.world(), []) else {
            return Err(refuse(translator, EPERM.get()));
        };
        let mut rdma = abi::spdk_memory_domain_rdma_ctx {
            size: size_of::<abi::spdk_memory_domain_rdma_ctx>(),
            ibv_pd: pd.as_ptr(),
        };
        let mut ctx = abi::spdk_memory_domain_ctx {
            size: size_of::<abi::spdk_memory_domain_ctx>(),
            user_ctx: (&raw mut rdma).cast(),
            user_ctx_size: size_of::<abi::spdk_memory_domain_rdma_ctx>(),
        };
        let mut made = ptr::null_mut();
        // SAFETY: `made` is valid for the write; `ctx` and the context it names are valid for
        // their sizes, and copied; `id` is a C string, copied.
        let code = unsafe {
            lib.spdk_memory_domain_create(
                &raw mut made,
                abi::spdk_dma_device_type::TYPE_RDMA,
                &raw mut ctx,
                id.as_ptr(),
            )
        };
        let Some(raw) = NonNull::new(made).filter(|_| code == 0) else {
            return Err(CreateError {
                entry,
                spec: translator,
                source: io::Error::from_raw_os_error(-code),
            });
        };
        // SAFETY: the domain was made just now; `translate::<X>` reads the context every
        // caller passes as an `X`, which `context` answers, until the domain is destroyed.
        unsafe { lib.spdk_memory_domain_set_translation(raw.as_ptr(), translate::<X>) };
        Ok(Self {
            counted: Counted::with_creator(
                Made {
                    raw,
                    pd,
                    destroy: lib.only::<spdk_memory_domain_destroy>(),
                    translator: Box::new(translator),
                },
                creator,
            ),
        })
    }

    /// The domain, for an I/O's options (`memory_domain`) and SPDK's calls. Never pass it to
    /// `spdk_memory_domain_destroy`: drop the last count.
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::spdk_memory_domain {
        self.counted.raw.as_ptr()
    }

    /// The protection domain (`struct ibv_pd *`) it was made over.
    #[must_use]
    pub fn pd(&self) -> NonNull<c_void> {
        self.counted.pd
    }

    /// The context every translation of the domain is asked with: an I/O's
    /// `memory_domain_ctx`. Good while a count is held.
    #[must_use]
    pub fn context(&self) -> *mut c_void {
        ptr::from_ref::<X>(&self.counted.translator)
            .cast_mut()
            .cast()
    }

    /// The translator.
    #[must_use]
    pub fn translator(&self) -> &X {
        &self.counted.translator
    }

    /// How many counts are held, this one included.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// The process that made it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }
}

impl<W: World, X: Translate> Clone for MemoryDomain<W, X> {
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World, X: Translate> fmt::Debug for MemoryDomain<W, X> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryDomain")
            .field("raw", &self.counted.raw)
            .field("counts", &self.counted.counts())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use core::ffi::c_void;
    use core::mem::size_of;
    use core::ptr::{self, NonNull};

    use devlib::errno::EINVAL;

    use super::{Translate, Translation, translate};
    use crate::abi;

    /// Answers one range: 64 bytes at `at`, as iova 0x1000.
    struct One {
        at: usize,
    }

    // SAFETY: a test translator that no device ever reads through.
    unsafe impl Translate for One {
        fn translate(&self, addr: NonNull<u8>, len: usize) -> Option<Translation> {
            let offset = addr.as_ptr().addr().checked_sub(self.at)?;
            (offset + len <= 64).then_some(Translation {
                iova: 0x1000 + offset as u64,
                lkey: 7,
                rkey: 9,
            })
        }
    }

    fn call(
        ctx: *mut c_void,
        addr: *mut c_void,
        len: usize,
        result: *mut abi::spdk_memory_domain_translation_result,
    ) -> i32 {
        // SAFETY: the context is a live `One` or null; `result` is null or a live structure
        // whose `size` the test sets.
        unsafe {
            translate::<One>(
                ptr::null_mut(),
                ctx,
                ptr::null_mut(),
                ptr::null_mut(),
                addr,
                len,
                result,
            )
        }
    }

    #[test]
    fn the_translation_writes_one_range_and_refuses_what_it_cannot_read_or_write() {
        let mut buf = [0_u8; 64];
        let at = buf.as_mut_ptr();
        let mut one = One { at: at.addr() };
        let ctx = (&raw mut one).cast::<c_void>();
        let mut result = abi::spdk_memory_domain_translation_result {
            size: size_of::<abi::spdk_memory_domain_translation_result>(),
            ..Default::default()
        };
        // SAFETY: 16 bytes in of a 64-byte buffer.
        let inside = unsafe { at.add(16) }.cast::<c_void>();
        assert_eq!(call(ctx, inside, 32, &raw mut result), 0);
        assert_eq!(result.iov_count, 1);
        assert_eq!(result.iov.iov_base.addr(), 0x1010);
        assert_eq!(result.iov.iov_len, 32);
        assert_eq!((result.rdma.lkey, result.rdma.rkey), (7, 9));
        let einval = -EINVAL.get();
        assert_eq!(
            call(ctx, inside, 64, &raw mut result),
            einval,
            "past the range"
        );
        assert_eq!(
            call(ptr::null_mut(), inside, 8, &raw mut result),
            einval,
            "no context"
        );
        assert_eq!(call(ctx, inside, 8, ptr::null_mut()), einval, "no result");
        assert_eq!(
            call(ctx, ptr::null_mut(), 8, &raw mut result),
            einval,
            "no address"
        );
        let mut short = abi::spdk_memory_domain_translation_result {
            size: 8,
            ..Default::default()
        };
        assert_eq!(
            call(ctx, inside, 8, &raw mut short),
            einval,
            "a short result"
        );
        assert_eq!(short.iov_count, 0, "nothing written past its size");
    }
}
