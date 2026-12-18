//! Semaphores, owned and counted: [`Semaphore`], a [`Timeline`] the host reads, waits on and
//! signals, or a [`Binary`] one work signals.

use core::fmt;
use core::marker::PhantomData;
use core::ptr::{self, NonNull};
use std::os::fd::{FromRawFd, OwnedFd};

use devlib::{Counted, Creator, Undo, Undone};
use worldports::{Call, Clock, FdOf, OpaqueFd, Os, ShareFds, SyncFile, Timestamp, World};

use crate::abi;
use crate::catalogue::{
    vkCreateSemaphore, vkGetSemaphoreCounterValue, vkGetSemaphoreFdKHR, vkImportSemaphoreFdKHR,
    vkSignalSemaphore, vkWaitSemaphores,
};
use crate::device::{Device, SEMAPHORE_FD};
use crate::error::{CallError, CreateError, DestroyError, ImportError, Refusal, check};
use crate::handover::give_up;

mod sealed {
    pub trait Sealed {}
}

/// A semaphore's type: [`Timeline`] or [`Binary`], each with the spec it is made from.
pub trait SemaphoreType: sealed::Sealed + Send + Sync + 'static {
    /// What a semaphore of the type is made from.
    type Spec: Copy + fmt::Debug;
    /// The type as Vulkan names it.
    const KIND: abi::VkSemaphoreType;
    /// The counter's first value: 0 for a binary semaphore.
    fn initial(spec: &Self::Spec) -> u64;
    /// Whether it may be exported.
    fn exportable(spec: &Self::Spec) -> bool;
    /// The handle types it is exported as, where the device offers them and they may be asked
    /// together; empty where not.
    fn handle_types<W: World>(
        device: &Device<W>,
        spec: &Self::Spec,
    ) -> abi::VkExternalSemaphoreHandleTypeFlags;
}

/// A timeline semaphore: a 64-bit counter work and the host move up, which the host reads and
/// waits for.
#[derive(Debug)]
pub enum Timeline {}

/// A binary semaphore: signalled by work and unsignalled by the wait that consumes it.
#[derive(Debug)]
pub enum Binary {}

impl sealed::Sealed for Timeline {}
impl sealed::Sealed for Binary {}

/// What a timeline is made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct TimelineSpec {
    /// The counter's first value.
    pub initial: u64,
    /// Whether it may be exported as an opaque descriptor.
    pub exportable: bool,
}

/// What a binary semaphore is made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct BinarySpec {
    /// Whether it may be exported: by default as an opaque descriptor and a sync file, each
    /// where offered.
    pub exportable: bool,
    /// The one handle type to ask, where a device offers both but not together
    /// ([`SemaphoreExports::binary_both`](crate::SemaphoreExports::binary_both)); `None` asks
    /// every type offered, and is refused `NotExportable` there.
    pub only: Option<BinaryHandle>,
}

/// One handle type a binary semaphore is exported as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryHandle {
    /// An opaque descriptor.
    OpaqueFd,
    /// A sync file.
    SyncFile,
}

impl SemaphoreType for Timeline {
    type Spec = TimelineSpec;
    const KIND: abi::VkSemaphoreType = abi::VkSemaphoreType::TIMELINE;
    fn initial(spec: &TimelineSpec) -> u64 {
        spec.initial
    }
    fn exportable(spec: &TimelineSpec) -> bool {
        spec.exportable
    }
    fn handle_types<W: World>(
        device: &Device<W>,
        _: &TimelineSpec,
    ) -> abi::VkExternalSemaphoreHandleTypeFlags {
        if device
            .physical()
            .facts()
            .semaphore_exports
            .timeline_opaque_fd
        {
            abi::VkExternalSemaphoreHandleTypeFlags::OPAQUE_FD_BIT
        } else {
            abi::VkExternalSemaphoreHandleTypeFlags::empty()
        }
    }
}

impl SemaphoreType for Binary {
    type Spec = BinarySpec;
    const KIND: abi::VkSemaphoreType = abi::VkSemaphoreType::BINARY;
    fn initial(_: &BinarySpec) -> u64 {
        0
    }
    fn exportable(spec: &BinarySpec) -> bool {
        spec.exportable
    }
    fn handle_types<W: World>(
        device: &Device<W>,
        spec: &BinarySpec,
    ) -> abi::VkExternalSemaphoreHandleTypeFlags {
        let offered = device.physical().facts().semaphore_exports;
        let none = abi::VkExternalSemaphoreHandleTypeFlags::empty();
        let opaque = abi::VkExternalSemaphoreHandleTypeFlags::OPAQUE_FD_BIT;
        let sync = abi::VkExternalSemaphoreHandleTypeFlags::SYNC_FD_BIT;
        match spec.only {
            Some(BinaryHandle::OpaqueFd) if offered.binary_opaque_fd => opaque,
            Some(BinaryHandle::SyncFile) if offered.binary_sync_fd => sync,
            Some(_) => none,
            None => match (offered.binary_opaque_fd, offered.binary_sync_fd) {
                (true, true) if offered.binary_both => opaque | sync,
                // Both offered, but not together: the spec must name one.
                (true, true) => none,
                (true, false) => opaque,
                (false, true) => sync,
                (false, false) => none,
            },
        }
    }
}

/// The semaphore a [`Semaphore`] counts.
pub(crate) struct Made<W: World> {
    raw: NonNull<abi::VkSemaphore_T>,
    device: Device<W>,
    exports: abi::VkExternalSemaphoreHandleTypeFlags,
}

// SAFETY: a semaphore may be used from any thread; `Made` is reached only through its
// `Counted`, which shares it read-only and undoes it once.
unsafe impl<W: World> Send for Made<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Made<W> {}

impl<W: World> Undo for Made<W> {
    const WHAT: &str = "VkSemaphore";
    type World = W;
    fn world(&self) -> &W {
        self.device.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the semaphore was this value's and its last count is going; no queue
        // operation on it is pending, by the contract of whatever submitted one.
        unsafe {
            self.device.rows().always().vkDestroySemaphore(
                self.device.as_ptr(),
                self.raw.as_ptr(),
                ptr::null(),
            );
        }
        Undone::Done
    }
}

/// A semaphore, owned and counted: destroyed (`vkDestroySemaphore`) when its last count is
/// dropped. It holds a count of its device.
pub struct Semaphore<W: World, T: SemaphoreType> {
    counted: Counted<Made<W>>,
    kind: PhantomData<T>,
}

impl<W: World, T: SemaphoreType> Clone for Semaphore<W, T> {
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
            kind: PhantomData,
        }
    }
}

impl<W: World, T: SemaphoreType> Semaphore<W, T> {
    /// Makes a semaphore of type `T` (`vkCreateSemaphore`), exportable if the spec asks.
    ///
    /// # Errors
    ///
    /// The spec back, with, before any call: `NotEnabled` for an export on a device made
    /// without `VK_KHR_external_semaphore_fd`; `NotExportable` where the device offers the
    /// types asked not together (a binary spec names one in `only`), or offers no
    /// export of the type (`vkGetPhysicalDeviceExternalSemaphoreProperties`: llvmpipe offers a
    /// timeline none); `Forked`. Then the library's refusal.
    pub fn new(device: &Device<W>, spec: T::Spec) -> Result<Self, CreateError<T::Spec>> {
        let entry = vkCreateSemaphore::ENTRY;
        let refuse = |spec, why| Err(CreateError::new(entry, spec, why));
        let Some(creator) = Creator::over(device.world(), [device.creator()]) else {
            return refuse(spec, Refusal::Forked);
        };
        let exports = if T::exportable(&spec) {
            if !device.extensions().semaphore_fd {
                return refuse(spec, Refusal::NotEnabled(SEMAPHORE_FD));
            }
            let types = T::handle_types(device, &spec);
            if types == abi::VkExternalSemaphoreHandleTypeFlags::empty() {
                return refuse(spec, Refusal::NotExportable);
            }
            types
        } else {
            abi::VkExternalSemaphoreHandleTypeFlags::empty()
        };
        // SAFETY: the export types are ones the device offers for this type, together where
        // more than one (their `compatibleHandleTypes`), and it was made with the extension.
        match unsafe { create(device, T::KIND, T::initial(&spec), exports) } {
            Ok(raw) => Ok(Self::adopted(device, creator, raw, exports)),
            Err(why) => refuse(spec, why),
        }
    }

    fn adopted(
        device: &Device<W>,
        creator: Creator,
        raw: NonNull<abi::VkSemaphore_T>,
        exports: abi::VkExternalSemaphoreHandleTypeFlags,
    ) -> Self {
        Self {
            counted: Counted::with_creator(
                Made {
                    raw,
                    device: device.clone(),
                    exports,
                },
                creator,
            ),
            kind: PhantomData,
        }
    }

    /// The handle as C takes it; never null. Never pass it to `vkDestroySemaphore`.
    #[must_use]
    pub fn as_ptr(&self) -> abi::VkSemaphore {
        self.counted.raw.as_ptr()
    }

    /// Its device.
    #[must_use]
    pub fn device(&self) -> &Device<W> {
        &self.counted.device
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

    /// Destroys the semaphore now, if this is its last count.
    ///
    /// # Errors
    ///
    /// The semaphore back, with `Shared` while a clone holds a count, or `Forked` in a process
    /// that did not make it (no call is made).
    pub fn destroy(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|made| {
                made.undo();
                Ok(())
            })
            .map_err(|(counted, why)| {
                DestroyError::of(&why, counted, |counted| Self {
                    counted,
                    kind: PhantomData,
                })
            })
    }

    fn forked(&self, entry: &'static str) -> Result<(), CallError> {
        if self.counted.creator().is_current(self.device().world()) {
            Ok(())
        } else {
            Err(CallError::new(entry, Refusal::Forked))
        }
    }

    /// Exports the semaphore as handle type `handle` (`vkGetSemaphoreFdKHR`), adopted into the
    /// world; `None` where the driver answered -1, which a sync file's export may for a payload
    /// already signalled. Any other negative answer is refused, `ERROR_INVALID_EXTERNAL_HANDLE`.
    fn export(
        &self,
        handle: abi::VkExternalSemaphoreHandleTypeFlags,
    ) -> Result<Option<FdOf<W>>, CallError> {
        let entry = vkGetSemaphoreFdKHR::ENTRY;
        if !self.counted.exports.contains(handle) {
            return Err(CallError::new(entry, Refusal::NotExportable));
        }
        self.forked(entry)?;
        let device = self.device();
        let Some(get) = device.rows().offered::<vkGetSemaphoreFdKHR>() else {
            return Err(CallError::new(entry, Refusal::NotEnabled(SEMAPHORE_FD)));
        };
        let info = abi::VkSemaphoreGetFdInfoKHR {
            semaphore: self.as_ptr(),
            handleType: handle,
            ..abi::VkSemaphoreGetFdInfoKHR::new()
        };
        let mut fd = -1;
        // SAFETY: the semaphore is live and was made to export this handle type; `fd` is valid
        // for the write.
        let code =
            unsafe { get.vkGetSemaphoreFdKHR(device.as_ptr(), &raw const info, &raw mut fd) };
        check(entry, code)?;
        if fd == -1 {
            return Ok(None);
        }
        if fd < 0 {
            // No meaning the specification gives: no descriptor, refused as the opaque path
            // refuses a missing one.
            return Err(CallError::new(
                entry,
                Refusal::Vulkan(abi::VkResult::ERROR_INVALID_EXTERNAL_HANDLE),
            ));
        }
        // SAFETY: the driver answered a new descriptor, not -1, which is this call's to close,
        // once.
        let owned = unsafe { OwnedFd::from_raw_fd(fd) };
        device
            .world()
            .os()
            .adopt_fd(owned)
            .map(Some)
            .map_err(|back| CallError::new(entry, Refusal::Unadopted(back.error.kind())))
    }

    /// An opaque export, where no descriptor is a driver's fault.
    fn export_opaque(&self) -> Result<FdOf<W>, CallError> {
        self.export(abi::VkExternalSemaphoreHandleTypeFlags::OPAQUE_FD_BIT)?
            .ok_or_else(|| {
                CallError::new(
                    vkGetSemaphoreFdKHR::ENTRY,
                    Refusal::Vulkan(abi::VkResult::ERROR_INVALID_EXTERNAL_HANDLE),
                )
            })
    }
}

impl<W: World> Semaphore<W, Timeline> {
    /// The counter (`vkGetSemaphoreCounterValue`).
    ///
    /// # Errors
    ///
    /// `Forked`; the library's refusal (`ERROR_DEVICE_LOST`).
    pub fn value(&self) -> Result<u64, CallError> {
        let entry = vkGetSemaphoreCounterValue::ENTRY;
        self.forked(entry)?;
        let mut value = 0;
        // SAFETY: the semaphore is a live timeline; `value` is valid for the write.
        let code = unsafe {
            self.device().rows().vkGetSemaphoreCounterValue(
                self.device().as_ptr(),
                self.as_ptr(),
                &raw mut value,
            )
        };
        check(entry, code)?;
        Ok(value)
    }

    /// Waits until the counter reaches `value`, or `deadline` on the world's clock passes
    /// (`vkWaitSemaphores`): `Some` when it did, `None` when the deadline came first.
    ///
    /// # Errors
    ///
    /// `Forked`; the library's refusal (`ERROR_DEVICE_LOST`, sticky).
    pub fn wait_by(&self, value: u64, deadline: Timestamp) -> Result<Option<()>, CallError> {
        let entry = vkWaitSemaphores::ENTRY;
        self.forked(entry)?;
        let device = self.device();
        let now = device.world().clock().now();
        let timeout = u64::try_from(deadline.saturating_since(now).as_nanos()).unwrap_or(u64::MAX);
        let semaphore = self.as_ptr();
        let info = abi::VkSemaphoreWaitInfo {
            semaphoreCount: 1,
            pSemaphores: &raw const semaphore,
            pValues: &raw const value,
            ..abi::VkSemaphoreWaitInfo::new()
        };
        // SAFETY: the semaphore is a live timeline; the structure and its arrays are live for
        // the call.
        let code = unsafe {
            device
                .rows()
                .vkWaitSemaphores(device.as_ptr(), &raw const info, timeout)
        };
        if check(entry, code)? == abi::VkResult::TIMEOUT {
            return Ok(None);
        }
        Ok(Some(()))
    }

    /// Moves the counter to `value` from the host (`vkSignalSemaphore`).
    ///
    /// # Errors
    ///
    /// `Forked`; the library's refusal.
    ///
    /// # Safety
    ///
    /// `value` is above the counter and above every signal of it still pending. The driver
    /// takes a lower one (the A1000 did), and the specification calls it undefined.
    pub unsafe fn signal(&self, value: u64) -> Result<(), CallError> {
        let entry = vkSignalSemaphore::ENTRY;
        self.forked(entry)?;
        let info = abi::VkSemaphoreSignalInfo {
            semaphore: self.as_ptr(),
            value,
            ..abi::VkSemaphoreSignalInfo::new()
        };
        let device = self.device();
        // SAFETY: the caller's contract for the value; the semaphore is a live timeline.
        let code = unsafe {
            device
                .rows()
                .vkSignalSemaphore(device.as_ptr(), &raw const info)
        };
        check(entry, code).map(drop)
    }

    /// Exports the timeline as an opaque descriptor, labelled [`Timeline`]: what another API on
    /// this GPU, or another device object of it, imports.
    ///
    /// # Errors
    ///
    /// `NotExportable` where it was not made exportable; `Forked`; the library's refusal;
    /// `Unadopted`; `ERROR_INVALID_EXTERNAL_HANDLE` where the driver answered success with no
    /// descriptor.
    pub fn export_opaque_fd(&self) -> Result<OpaqueFd<FdOf<W>, Timeline>, CallError> {
        let fd = self.export_opaque()?;
        // SAFETY: the descriptor is this timeline's own opaque export, which is what the label
        // says.
        Ok(unsafe { OpaqueFd::new(fd).label::<Timeline>() })
    }

    /// Makes a timeline that shares the counter behind `fd` (`vkCreateSemaphore`, then
    /// `vkImportSemaphoreFdKHR`, permanent). The driver takes the descriptor on success; on a
    /// failure it comes back open and the new semaphore is destroyed.
    ///
    /// # Errors
    ///
    /// The descriptor back, with: `NotEnabled` for a device made without
    /// `VK_KHR_external_semaphore_fd`; `Forked`; `Unadopted`; the library's refusal.
    ///
    /// # Safety
    ///
    /// `fd` is a timeline semaphore's opaque export from a device whose device and driver UUIDs
    /// are this device's. A wrong one breaks every later opaque import on the A1000's device
    /// (`ERROR_INITIALIZATION_FAILED`).
    ///
    /// No other thread places a descriptor at the top of the table (`dup2`, `dup3` or
    /// `F_DUPFD` aimed within [`RESERVE`](devlib::handover::RESERVE) of the soft
    /// `RLIMIT_NOFILE`) during the call, and fewer than the soft limit less `RESERVE`
    /// descriptors are open (else an ordinary `dup` lands there too): the number the import is
    /// given is placed there, and is closed after a failure only while it is still the same
    /// file. devlib's own imports hold one lock for this, so they never race each other.
    pub unsafe fn import_opaque_fd(
        device: &Device<W>,
        fd: OpaqueFd<FdOf<W>, Timeline>,
    ) -> Result<Self, CreateError<OpaqueFd<FdOf<W>, Timeline>>>
    where
        W: ShareFds,
    {
        let entry = vkImportSemaphoreFdKHR::ENTRY;
        let refuse = |fd, why| Err(CreateError::new(entry, fd, why));
        let Some(creator) = Creator::over(device.world(), [device.creator()]) else {
            return refuse(fd, Refusal::Forked);
        };
        let Some(import) = device.rows().offered::<vkImportSemaphoreFdKHR>() else {
            return refuse(fd, Refusal::NotEnabled(SEMAPHORE_FD));
        };
        if !device.extensions().semaphore_fd {
            return refuse(fd, Refusal::NotEnabled(SEMAPHORE_FD));
        }
        let empty = abi::VkExternalSemaphoreHandleTypeFlags::empty();
        // SAFETY: a plain timeline, exported nowhere.
        let raw = match unsafe { create(device, Timeline::KIND, 0, empty) } {
            Ok(raw) => raw,
            Err(why) => return refuse(fd, why),
        };
        let made = Self::adopted(device, creator, raw, empty);
        let given = match give_up(device.world(), fd) {
            Ok(given) => given,
            Err((fd, why)) => return refuse(fd, why),
        };
        let info = abi::VkImportSemaphoreFdInfoKHR {
            semaphore: made.as_ptr(),
            handleType: abi::VkExternalSemaphoreHandleTypeFlags::OPAQUE_FD_BIT,
            fd: given.number(),
            ..abi::VkImportSemaphoreFdInfoKHR::new()
        };
        // SAFETY: the caller's contract for the descriptor; the semaphore is live and a
        // timeline, as the export was; the number is the program's to give.
        let code = unsafe { import.vkImportSemaphoreFdKHR(device.as_ptr(), &raw const info) };
        if code.failed() {
            // SAFETY: the number was handed to this one import, which failed.
            let keep = unsafe { given.settle_failed(device.world()) };
            // SAFETY: the duplicate is of the descriptor the caller labelled a timeline's.
            let back = unsafe { OpaqueFd::new(keep).label::<Timeline>() };
            return refuse(back, Refusal::Vulkan(code));
        }
        given.succeeded(device.world());
        Ok(made)
    }
}

impl<W: World> Semaphore<W, Binary> {
    /// Exports a sync file of the semaphore's pending signal (`vkGetSemaphoreFdKHR`, copy
    /// transference); the export also unsignals it. `None` where the signal has already
    /// completed and the driver answers -1 for it, as the specification allows: there is
    /// nothing to wait for.
    ///
    /// # Errors
    ///
    /// `NotExportable` where it was not made exportable as a sync file; `Forked`; the
    /// library's refusal; `Unadopted`.
    ///
    /// # Safety
    ///
    /// A signal of the semaphore has been submitted, as a sync file's copy transference
    /// requires.
    pub unsafe fn export_sync_file(&self) -> Result<Option<SyncFile<FdOf<W>>>, CallError> {
        let fd = self.export(abi::VkExternalSemaphoreHandleTypeFlags::SYNC_FD_BIT)?;
        // SAFETY: the driver exported it as a sync file, its kernel object.
        Ok(fd.map(|fd| unsafe { SyncFile::from_exported(fd) }))
    }

    /// Imports a sync file into the semaphore, temporarily: the next wait consumes it
    /// (`vkImportSemaphoreFdKHR`). The driver takes the descriptor on success; on a failure it
    /// comes back open.
    ///
    /// # Errors
    ///
    /// The sync file back, with: `NotEnabled`; `Forked`; `Unadopted`; the library's refusal.
    ///
    /// # Safety
    ///
    /// No queue operation on the semaphore is pending.
    ///
    /// No other thread places a descriptor at the top of the table (`dup2`, `dup3` or
    /// `F_DUPFD` aimed within [`RESERVE`](devlib::handover::RESERVE) of the soft
    /// `RLIMIT_NOFILE`) during the call, and fewer than the soft limit less `RESERVE`
    /// descriptors are open (else an ordinary `dup` lands there too): the number the import is
    /// given is placed there, and is closed after a failure only while it is still the same
    /// file. devlib's own imports hold one lock for this, so they never race each other.
    pub unsafe fn import_sync_file(
        &self,
        file: SyncFile<FdOf<W>>,
    ) -> Result<(), ImportError<SyncFile<FdOf<W>>>>
    where
        W: ShareFds,
    {
        let entry = vkImportSemaphoreFdKHR::ENTRY;
        if let Err(e) = self.forked(entry) {
            return Err(ImportError::new(entry, file, e.error().clone()));
        }
        let device = self.device();
        let Some(import) = device.rows().offered::<vkImportSemaphoreFdKHR>() else {
            return Err(ImportError::new(
                entry,
                file,
                Refusal::NotEnabled(SEMAPHORE_FD),
            ));
        };
        let given = match give_up(device.world(), file) {
            Ok(given) => given,
            Err((file, why)) => return Err(ImportError::new(entry, file, why)),
        };
        let info = abi::VkImportSemaphoreFdInfoKHR {
            semaphore: self.as_ptr(),
            flags: abi::VkSemaphoreImportFlags::TEMPORARY_BIT,
            handleType: abi::VkExternalSemaphoreHandleTypeFlags::SYNC_FD_BIT,
            fd: given.number(),
            ..abi::VkImportSemaphoreFdInfoKHR::new()
        };
        // SAFETY: the caller's contract; the descriptor is a sync file (its type says so); the
        // number is the program's to give.
        let code = unsafe { import.vkImportSemaphoreFdKHR(device.as_ptr(), &raw const info) };
        if code.failed() {
            // SAFETY: the number was handed to this one import, which failed.
            let keep = unsafe { given.settle_failed(device.world()) };
            // SAFETY: the duplicate is of the sync file the caller gave.
            let back = unsafe { SyncFile::from_exported(keep) };
            return Err(ImportError::new(entry, back, Refusal::Vulkan(code)));
        }
        given.succeeded(device.world());
        Ok(())
    }
}

impl<W: World, T: SemaphoreType> fmt::Debug for Semaphore<W, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Semaphore")
            .field("raw", &self.as_ptr())
            .field("kind", &T::KIND)
            .finish_non_exhaustive()
    }
}

/// Makes a semaphore of `kind`, counting from `initial`, exportable as `exports`.
///
/// # Safety
///
/// `exports` is empty, or handle types the device offers for `kind`, on a device made with
/// `VK_KHR_external_semaphore_fd`.
unsafe fn create<W: World>(
    device: &Device<W>,
    kind: abi::VkSemaphoreType,
    initial: u64,
    exports: abi::VkExternalSemaphoreHandleTypeFlags,
) -> Result<NonNull<abi::VkSemaphore_T>, Refusal> {
    let export = abi::VkExportSemaphoreCreateInfo {
        handleTypes: exports,
        ..abi::VkExportSemaphoreCreateInfo::new()
    };
    let typed = abi::VkSemaphoreTypeCreateInfo {
        pNext: if exports == abi::VkExternalSemaphoreHandleTypeFlags::empty() {
            ptr::null()
        } else {
            (&raw const export).cast()
        },
        semaphoreType: kind,
        initialValue: initial,
        ..abi::VkSemaphoreTypeCreateInfo::new()
    };
    let info = abi::VkSemaphoreCreateInfo {
        pNext: (&raw const typed).cast(),
        ..abi::VkSemaphoreCreateInfo::new()
    };
    let mut raw: abi::VkSemaphore = ptr::null_mut();
    // SAFETY: the caller's contract; the device is live; the structures are live for the call;
    // `raw` is valid for the write; the semaphore is destroyed once, by the owner's undo.
    let code = unsafe {
        device
            .rows()
            .vkCreateSemaphore(device.as_ptr(), &raw const info, ptr::null(), &raw mut raw)
    };
    if code.failed() {
        return Err(Refusal::Vulkan(code));
    }
    NonNull::new(raw).ok_or(Refusal::Vulkan(abi::VkResult::ERROR_INITIALIZATION_FAILED))
}
