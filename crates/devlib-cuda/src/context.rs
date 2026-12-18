//! A device's primary context, owned and counted: [`Context`], made current on a thread by
//! [`Current`].

use core::ffi::c_int;
use core::fmt;
use core::marker::PhantomData;
use core::ptr;

use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi::{self, CUresult};
use crate::catalogue::{
    Bound, cuCtxPopCurrent_v2, cuCtxPushCurrent_v2, cuDeviceGet, cuDeviceGetUuid_v2,
    cuDevicePrimaryCtxRelease_v2, cuDevicePrimaryCtxRetain, cuFlushGPUDirectRDMAWrites, cuInit,
};
use crate::error::{CallError, DestroyError, check};

/// A device's 16-byte UUID, as the driver answers it (`cuDeviceGetUuid`): what names the one
/// GPU to another library (Vulkan's `deviceUUID` is the same bytes).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Uuid(pub [u8; 16]);

/// As `nvidia-smi` prints it: `GPU-` and the bytes in 8-4-4-4-12 hex.
impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GPU-")?;
        for (i, byte) in self.0.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                f.write_str("-")?;
            }
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// The retained primary context a [`Context`] counts.
struct Retained<W: World> {
    raw: abi::CUcontext,
    device: abi::CUdevice,
    uuid: Uuid,
    release: Bound<W, One<cuDevicePrimaryCtxRelease_v2>>,
    push: Bound<W, One<cuCtxPushCurrent_v2>>,
    pop: Bound<W, One<cuCtxPopCurrent_v2>>,
}

// SAFETY: a context may be used from any thread; `Retained` is reached only through its
// `Counted`, which shares it read-only and undoes it once.
unsafe impl<W: World> Send for Retained<W> {}
// SAFETY: as above: `&Retained` reads its own fields.
unsafe impl<W: World> Sync for Retained<W> {}

impl<W: World> Undo for Retained<W> {
    const WHAT: &str = "CUcontext";
    type World = W;
    fn world(&self) -> &W {
        self.release.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the retain was this value's, its last count is going, and nothing made in
        // the context is left (each holds a count).
        let code = unsafe {
            self.release
                .always()
                .cuDevicePrimaryCtxRelease_v2(self.device)
        };
        Undone::by_code(code.0)
    }
}

/// A device's primary context, retained, owned and counted: released when its last count is
/// dropped.
///
/// The primary context is the one the runtime API and every other library in the process
/// share for the device; retaining it is what keeps it alive. `Clone` adds a count, and
/// everything made in it ([`VmmAllocation`](crate::VmmAllocation)) holds one. A drop in a
/// process that did not retain it (a forked child) calls nothing.
///
/// Calls that need it current on the calling thread run inside [`current`](Self::current)'s
/// guard.
pub struct Context<W: World> {
    counted: Counted<Retained<W>>,
}

impl<W: World> Context<W> {
    /// Retains the primary context of the device numbered `ordinal`, initialising the driver
    /// first (`cuInit` may be called any number of times).
    ///
    /// # Errors
    ///
    /// The first refusal: `cuInit`'s (`NO_DEVICE`), `cuDeviceGet`'s (`INVALID_DEVICE` for an
    /// ordinal past the last), the UUID's, or the retain's.
    #[track_caller]
    pub fn primary<T>(lib: &Bound<W, T>, ordinal: c_int) -> Result<Self, CallError>
    where
        T: Binds<cuInit>
            + Binds<cuDeviceGet>
            + Binds<cuDeviceGetUuid_v2>
            + Binds<cuDevicePrimaryCtxRetain>
            + Binds<cuDevicePrimaryCtxRelease_v2>
            + Binds<cuCtxPushCurrent_v2>
            + Binds<cuCtxPopCurrent_v2>,
    {
        // SAFETY: `cuInit` takes 0.
        check(cuInit::ENTRY, unsafe { lib.cuInit(0) })?;
        let mut device = abi::CUdevice::INVALID;
        // SAFETY: `device` is valid for the write.
        check(cuDeviceGet::ENTRY, unsafe {
            lib.cuDeviceGet(&raw mut device, ordinal)
        })?;
        let mut uuid = abi::CUuuid::default();
        // SAFETY: `uuid` is valid for the write, and the device is the driver's.
        check(cuDeviceGetUuid_v2::ENTRY, unsafe {
            lib.cuDeviceGetUuid_v2(&raw mut uuid, device)
        })?;
        let mut raw: abi::CUcontext = ptr::null_mut();
        // SAFETY: `raw` is valid for the write; the retain is released once, by the undo.
        let retained = unsafe { lib.cuDevicePrimaryCtxRetain(&raw mut raw, device) };
        check(cuDevicePrimaryCtxRetain::ENTRY, retained)?;
        Ok(Self {
            counted: Counted::new(Retained {
                raw,
                device,
                uuid: Uuid(uuid.bytes.map(|byte| byte.to_ne_bytes()[0])),
                release: lib.only::<cuDevicePrimaryCtxRelease_v2>(),
                push: lib.only::<cuCtxPushCurrent_v2>(),
                pop: lib.only::<cuCtxPopCurrent_v2>(),
            }),
        })
    }

    /// Releases the retain now.
    ///
    /// # Errors
    ///
    /// [`DestroyError`] with the context back: `Shared` while anything made in it, or a clone,
    /// holds a count; `Forked` in a process that did not retain it; or the release's refusal.
    pub fn release(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|held| {
                // SAFETY: as the undo's: this is the last count, in the retaining process.
                let code = unsafe { held.release.cuDevicePrimaryCtxRelease_v2(held.device) };
                check(cuDevicePrimaryCtxRelease_v2::ENTRY, code)
            })
            .map_err(|(counted, why)| DestroyError::of(why, counted, |counted| Self { counted }))
    }

    /// Makes the context current on the calling thread until the guard drops.
    ///
    /// The guard pushes the context on the thread's stack and pops it again, so whatever was
    /// current before is current after. Guards nest; one leaked with `mem::forget` leaves the
    /// context current, and the next guard's pop then pops the wrong one.
    ///
    /// # Errors
    ///
    /// `NOT_PERMITTED` in a process other than the one that retained it (a forked child, told by
    /// its pid), and no call is made; otherwise the push's refusal.
    pub fn current(&self) -> Result<Current<'_, W>, CallError> {
        let held = &*self.counted;
        if !self.counted.creator().has_current_pid(held.push.world()) {
            return Err(CallError {
                entry: cuCtxPushCurrent_v2::ENTRY,
                code: CUresult::NOT_PERMITTED,
            });
        }
        // SAFETY: the context is retained while `self` lives, which the guard borrows.
        let pushed = unsafe { held.push.cuCtxPushCurrent_v2(held.raw) };
        check(cuCtxPushCurrent_v2::ENTRY, pushed)?;
        Ok(Current {
            context: self,
            thread: PhantomData,
        })
    }

    /// Waits until the writes RDMA cards made to this device's memory before the call are
    /// seen by its work: `cuFlushGPUDirectRDMAWrites` with the context current, to the scope
    /// given. Where the device orders those writes itself
    /// (`GPU_DIRECT_RDMA_WRITES_ORDERING` is `OWNER` or more) the call returns at once.
    ///
    /// # Errors
    ///
    /// The push's refusal, or the flush's (`NOT_SUPPORTED` where the device cannot flush).
    pub fn flush_rdma_writes<T>(
        &self,
        lib: &Bound<W, T>,
        scope: abi::CUflushGPUDirectRDMAWritesScope,
    ) -> Result<(), CallError>
    where
        T: Binds<cuFlushGPUDirectRDMAWrites>,
    {
        let _current = self.current()?;
        let target = abi::CUflushGPUDirectRDMAWritesTarget::CURRENT_CTX;
        // SAFETY: the context is current on this thread for the call.
        let code = unsafe { lib.cuFlushGPUDirectRDMAWrites(target, scope) };
        check(cuFlushGPUDirectRDMAWrites::ENTRY, code)
    }

    /// The device the context is of.
    #[must_use]
    pub fn device(&self) -> abi::CUdevice {
        self.counted.device
    }

    /// The device's UUID.
    #[must_use]
    pub fn uuid(&self) -> Uuid {
        self.counted.uuid
    }

    /// The driver's handle, for calls this crate makes no owner for. It stays valid while
    /// `self` lives.
    #[must_use]
    pub fn as_raw(&self) -> abi::CUcontext {
        self.counted.raw
    }

    /// How many counts are held: this one, its clones, and what is made in it.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// The process that made it: the one whose last count undoes it, and the one that may
    /// make anything over it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }
}

impl<W: World> Clone for Context<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Context<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("device", &self.device())
            .field("uuid", &self.uuid())
            .field("counts", &self.counts())
            .finish()
    }
}

/// A [`Context`] current on the calling thread: popped when dropped. Not `Send`: a context is
/// current on one thread.
#[must_use = "the context is current only while the guard lives"]
pub struct Current<'c, W: World> {
    context: &'c Context<W>,
    thread: PhantomData<*const ()>,
}

impl<W: World> Current<'_, W> {
    /// The context that is current.
    #[must_use]
    pub fn context(&self) -> &Context<W> {
        self.context
    }
}

impl<W: World> Drop for Current<'_, W> {
    fn drop(&mut self) {
        let mut popped: abi::CUcontext = ptr::null_mut();
        // SAFETY: the guard's push made the context current on this thread, and `popped` is
        // valid for the write.
        let code = unsafe {
            self.context
                .counted
                .pop
                .always()
                .cuCtxPopCurrent_v2(&raw mut popped)
        };
        // Guards end in the order they were made (each borrows the scope it was made in);
        // one leaked with `mem::forget` makes a later pop take another context, which is
        // the leak's to answer for, not a reason to abort here.
        let _ = (code, popped);
    }
}

impl<W: World> fmt::Debug for Current<'_, W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Current").field(self.context).finish()
    }
}
