//! What a refused creation, call, import and end hand back, and why.

use core::ffi::CStr;
use core::fmt;
use std::io;

use devlib::{EndRefusal, LoadError, Version};
use worldports::DescriptorKind;

use crate::abi::VkResult;

/// Why a call was refused: the library's answer, or devlib's own check before any call.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Refusal {
    /// The library answered a failure: a negative `VkResult`.
    #[error("{0}")]
    Vulkan(VkResult),
    /// No physical device matched the selection.
    #[error("no physical device matched")]
    NoDevice,
    /// The physical device's API version is below 1.3, the floor of every row.
    #[error("the device's API is {api}, below 1.3")]
    TooOld {
        /// The version it answered.
        api: Version,
    },
    /// The device was not made with the extension the call needs.
    #[error("the device was not made with {0:?}")]
    NotEnabled(&'static CStr),
    /// The physical device does not offer the extension.
    #[error("the device does not offer {0:?}")]
    NotOffered(&'static CStr),
    /// The memory or semaphore was not made exportable as that handle type, or the device
    /// does not offer the export.
    #[error("not exportable as that handle type")]
    NotExportable,
    /// No memory type has what was asked for, or the index names none.
    #[error("no memory type has what was asked for")]
    NoMemoryType,
    /// The size is above the device's largest allocation, or the size of the heap the memory
    /// type is in.
    #[error("larger than the device allocates there, {most} bytes")]
    TooLarge {
        /// The largest the device allocates.
        most: u64,
    },
    /// `maxMemoryAllocationCount` allocations are live on the device, imports included.
    #[error("{most} allocations are live on the device, its most")]
    TooMany {
        /// The device's `maxMemoryAllocationCount`.
        most: u32,
    },
    /// A buffer or image usage bit this crate does not know: past Vulkan 1.3's featureless
    /// core.
    #[error("unknown usage bits {0:#x}")]
    UnknownUsage(u32),
    /// A format number that is not one of Vulkan 1.0's.
    #[error("unknown format {0}")]
    UnknownFormat(i32),
    /// The device makes no image of that format, size and usage with any modifier of the list.
    #[error("no modifier of the list suits such an image")]
    NoModifier,
    /// The address or length is not a multiple of the alignment the import needs.
    #[error("not aligned to {alignment} bytes")]
    Misaligned {
        /// The alignment needed.
        alignment: u64,
    },
    /// A size of zero, or a buffer or image of no usage: Vulkan allocates and describes
    /// nothing empty.
    #[error("empty: a size of zero, or no usage")]
    Empty,
    /// A free-form extension list, which only the `unsafe` `new_unchecked` constructor takes:
    /// its extensions' dependencies cannot be checked here.
    #[error("a free-form extension list is taken only by `new_unchecked`")]
    Unchecked,
    /// The device was not made with that queue.
    #[error("the device has no such queue")]
    NoQueue,
    /// The queue is already handed out.
    #[error("the queue is already handed out")]
    QueueTaken,
    /// This process is a forked child of the one that made the parent: nothing was called.
    #[error("a forked child makes nothing over its parent's objects")]
    Forked,
    /// The device's table could not be read through `vkGetDeviceProcAddr`, or the instance's
    /// rows not resolved.
    #[error(transparent)]
    Load(Box<LoadError>),
    /// The descriptor handed to an import is not of the kind it takes: what it is, as the
    /// world reads it (`os.descriptor_kind`).
    #[error("the descriptor is not of the kind the import takes: {0:?}")]
    WrongKind(DescriptorKind),
    /// The dma-buf's declared `size()` is not the buffer's own, which is this
    /// (`os.dma_buf_info`).
    #[error("the dma-buf's declared size is not its own, {actual}")]
    WrongSize {
        /// The buffer's own size.
        actual: u64,
    },
    /// The world did not adopt a descriptor the library exported; it was closed.
    #[error("the world did not adopt the exported descriptor: {0}")]
    Unadopted(io::ErrorKind),
    /// No descriptor number is free in the import reserve at the top of the table
    /// (`devlib::handover::RESERVE`): imports a driver kept fill it
    /// (`devlib::handover::kept` counts them). Close some imports, or raise the soft
    /// `RLIMIT_NOFILE`.
    #[error("no descriptor number is free in the import reserve")]
    DescriptorReserve,
    /// The soft `RLIMIT_NOFILE` is too low to keep an import reserve apart: raise it.
    #[error("the soft RLIMIT_NOFILE {soft} is too low to keep an import reserve")]
    DescriptorLimit {
        /// The soft limit read.
        soft: u64,
    },
}

/// A creation or import that did not happen: the entry, the spec handed back, and why.
///
/// A struct and not an enum of reasons: every failure hands the spec back beside its reason.
#[derive(thiserror::Error)]
#[error("{entry} was refused: {source}")]
pub struct CreateError<S> {
    entry: &'static str,
    spec: S,
    source: Refusal,
}

impl<S> CreateError<S> {
    pub(crate) fn new(entry: &'static str, spec: S, source: Refusal) -> Self {
        Self {
            entry,
            spec,
            source,
        }
    }

    /// Why.
    #[must_use]
    pub fn error(&self) -> &Refusal {
        &self.source
    }

    /// The spec, to try again.
    #[must_use]
    pub fn into_spec(self) -> S {
        self.spec
    }

    /// The spec and why.
    #[must_use]
    pub fn into_parts(self) -> (S, Refusal) {
        (self.spec, self.source)
    }
}

impl<S> fmt::Debug for CreateError<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreateError")
            .field("entry", &self.entry)
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

impl<S> From<CreateError<S>> for Refusal {
    fn from(e: CreateError<S>) -> Self {
        e.source
    }
}

/// A call on a borrowed owner that hands nothing back (an export, a signal, a wait, a queue):
/// the entry and why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{entry} was refused: {source}")]
pub struct CallError {
    entry: &'static str,
    source: Refusal,
}

impl CallError {
    pub(crate) fn new(entry: &'static str, source: Refusal) -> Self {
        Self { entry, source }
    }

    /// The entry that refused, or would have been called.
    #[must_use]
    pub fn entry(&self) -> &'static str {
        self.entry
    }

    /// Why.
    #[must_use]
    pub fn error(&self) -> &Refusal {
        &self.source
    }
}

impl From<CallError> for Refusal {
    fn from(e: CallError) -> Self {
        e.source
    }
}

/// `Ok` for a non-negative answer, and the entry's refusal for a negative one.
pub(crate) fn check(entry: &'static str, answer: VkResult) -> Result<VkResult, CallError> {
    if answer.failed() {
        Err(CallError::new(entry, Refusal::Vulkan(answer)))
    } else {
        Ok(answer)
    }
}

/// A temporary import into a live semaphore that did not happen: the descriptor comes back,
/// the caller's own, beside why.
#[derive(thiserror::Error)]
#[error("{entry} was refused: {source}")]
pub struct ImportError<T> {
    entry: &'static str,
    descriptor: T,
    source: Refusal,
}

impl<T> ImportError<T> {
    pub(crate) fn new(entry: &'static str, descriptor: T, source: Refusal) -> Self {
        Self {
            entry,
            descriptor,
            source,
        }
    }

    /// Why.
    #[must_use]
    pub fn error(&self) -> &Refusal {
        &self.source
    }

    /// The descriptor, open and the caller's.
    #[must_use]
    pub fn into_descriptor(self) -> T {
        self.descriptor
    }

    /// The descriptor and why.
    #[must_use]
    pub fn into_parts(self) -> (T, Refusal) {
        (self.descriptor, self.source)
    }
}

impl<T> fmt::Debug for ImportError<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportError")
            .field("entry", &self.entry)
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// Why an owner was not ended. Vulkan's destroys answer nothing, so no other reason exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NotEnded {
    /// Another holder has a count of it: a clone, or a child. It ends with the last count.
    #[error("another holder has a count of it")]
    Shared,
    /// This process is a forked child of the one that made it: nothing was called.
    #[error("a forked child does not end its parent's objects")]
    Forked,
}

/// An end that did not happen; the owner comes back, unchanged and live.
#[derive(thiserror::Error)]
#[error("it was not ended: {source}")]
pub struct DestroyError<O> {
    owner: O,
    source: NotEnded,
}

impl<O> DestroyError<O> {
    /// The owner, still live.
    #[must_use]
    pub fn into_owner(self) -> O {
        self.owner
    }

    /// Why it was not ended.
    #[must_use]
    pub fn error(&self) -> &NotEnded {
        &self.source
    }

    /// Both.
    #[must_use]
    pub fn into_parts(self) -> (O, NotEnded) {
        (self.owner, self.source)
    }

    /// The refusal of a counted end, with the owner rebuilt around what came back.
    pub(crate) fn of<T>(
        refusal: &EndRefusal<core::convert::Infallible>,
        owner: T,
        wrap: impl FnOnce(T) -> O,
    ) -> Self {
        Self {
            owner: wrap(owner),
            source: match refusal {
                EndRefusal::Forked => NotEnded::Forked,
                EndRefusal::Shared | EndRefusal::Failed(_) => NotEnded::Shared,
            },
        }
    }
}

impl<O> fmt::Debug for DestroyError<O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DestroyError")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}
