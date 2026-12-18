//! Device memory, owned and counted: [`Memory`], allocated with the exports it may give, or
//! imported from a descriptor or host pages.

use core::ffi::c_void;
use core::fmt;
use core::ops::BitOr;
use core::ptr::{self, NonNull};
use std::os::fd::{FromRawFd, OwnedFd};

use devlib::{Counted, Creator, Undo, Undone};
use worldports::{Call, DmaBuf, FdOf, OpaqueFd, Os, World};

use crate::abi;
use crate::catalogue::{vkAllocateMemory, vkGetMemoryFdKHR, vkMapMemory};
use crate::device::{DMA_BUF, Device, MEMORY_FD};
use crate::error::{CallError, CreateError, DestroyError, Refusal, check};
use crate::physical::Properties;

mod import;

pub use import::{DmaBufImport, HostImport, OpaqueImport};

/// The handle types memory is asked to export at allocation: none, or either, or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Exports(u32);

impl Exports {
    /// An opaque descriptor (`VK_KHR_external_memory_fd`): what another API on this GPU, or
    /// another device object of it, imports.
    pub const OPAQUE_FD: Self = Self(1);
    /// A dma-buf (`VK_EXT_external_memory_dma_buf`): what a card registers, or another driver
    /// imports.
    pub const DMA_BUF: Self = Self(2);

    /// No export.
    #[must_use]
    pub const fn empty() -> Self {
        Self(0)
    }

    /// Whether every export of `other` is one of these.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// The handle types, as `VkExternalMemoryHandleTypeFlags`.
    #[must_use]
    pub fn handle_types(self) -> abi::VkExternalMemoryHandleTypeFlags {
        let mut types = abi::VkExternalMemoryHandleTypeFlags::empty();
        if self.contains(Self::OPAQUE_FD) {
            types |= abi::VkExternalMemoryHandleTypeFlags::OPAQUE_FD_BIT;
        }
        if self.contains(Self::DMA_BUF) {
            types |= abi::VkExternalMemoryHandleTypeFlags::DMA_BUF_BIT_EXT;
        }
        types
    }
}

impl BitOr for Exports {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

/// What the CPU's caches do with a host-visible memory type's mapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caching {
    /// Cached: ordinary pages.
    Cached,
    /// Uncached or write-combined.
    Uncached,
}

/// A buffer's use, to ask its memory requirements without making it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferUse {
    /// Its size in bytes.
    pub size: u64,
    /// What it is used for.
    pub usage: abi::VkBufferUsageFlags,
    /// The exports its memory will be asked for.
    pub exports: Exports,
    /// Whether one queue family owns it at a time.
    pub sharing: abi::VkSharingMode,
}

impl BufferUse {
    /// A storage buffer, copied to and from, owned by one family at a time, exported nowhere:
    /// set `size` and `exports` on it.
    #[must_use]
    pub fn storage() -> Self {
        Self {
            size: 0,
            usage: abi::VkBufferUsageFlags::STORAGE_BUFFER_BIT
                | abi::VkBufferUsageFlags::TRANSFER_SRC_BIT
                | abi::VkBufferUsageFlags::TRANSFER_DST_BIT,
            exports: Exports::empty(),
            sharing: abi::VkSharingMode::EXCLUSIVE,
        }
    }
}

/// A buffer's memory requirements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Requirements {
    /// The bytes it needs.
    pub size: u64,
    /// The alignment of its offset in memory.
    pub alignment: u64,
    /// The memory types it may use: bit `i` for type `i`.
    pub memory_types: u32,
}

impl<W: World> Device<W> {
    /// The memory a buffer of `wanted`'s use would need, without making it
    /// (`vkGetDeviceBufferMemoryRequirements`). Asking for exports changes the types allowed.
    ///
    /// # Errors
    ///
    /// Before any call: `Empty` for a size of zero or no usage; `UnknownUsage` for a usage bit
    /// past Vulkan 1.3's featureless core; `NotEnabled` for an export whose extension the
    /// device was not made with; `NoQueue` for concurrent
    /// sharing, which needs a list of families `BufferUse` does not carry; `NotExportable` for
    /// exports the device does not offer together for the usage.
    pub fn buffer_requirements(&self, wanted: &BufferUse) -> Result<Requirements, Refusal> {
        if wanted.size == 0 || wanted.usage.0 == 0 {
            return Err(Refusal::Empty);
        }
        if wanted.usage.0 & !KNOWN_USAGE != 0 {
            return Err(Refusal::UnknownUsage(wanted.usage.0 & !KNOWN_USAGE));
        }
        let ext = self.extensions();
        if wanted.exports.contains(Exports::OPAQUE_FD) && !ext.memory_fd {
            return Err(Refusal::NotEnabled(MEMORY_FD));
        }
        if wanted.exports.contains(Exports::DMA_BUF) && !ext.dma_buf {
            return Err(Refusal::NotEnabled(DMA_BUF));
        }
        if wanted.sharing != abi::VkSharingMode::EXCLUSIVE {
            return Err(Refusal::NoQueue);
        }
        if !exportable_for(self, wanted.exports, wanted.usage) {
            return Err(Refusal::NotExportable);
        }
        let external = abi::VkExternalMemoryBufferCreateInfo {
            handleTypes: wanted.exports.handle_types(),
            ..abi::VkExternalMemoryBufferCreateInfo::new()
        };
        let info = abi::VkBufferCreateInfo {
            pNext: if wanted.exports == Exports::empty() {
                ptr::null()
            } else {
                (&raw const external).cast()
            },
            size: wanted.size,
            usage: wanted.usage,
            sharingMode: wanted.sharing,
            ..abi::VkBufferCreateInfo::new()
        };
        let asked = abi::VkDeviceBufferMemoryRequirements {
            pCreateInfo: &raw const info,
            ..abi::VkDeviceBufferMemoryRequirements::new()
        };
        let mut answer = abi::VkMemoryRequirements2::new();
        // SAFETY: the device is live while `&self` is; the size and usage are not empty, the
        // sharing exclusive and the exports offered together; the structures are live for the
        // call; the call makes nothing.
        unsafe {
            self.rows().vkGetDeviceBufferMemoryRequirements(
                self.as_ptr(),
                &raw const asked,
                &raw mut answer,
            );
        }
        let r = answer.memoryRequirements;
        Ok(Requirements {
            size: r.size,
            alignment: r.alignment,
            memory_types: r.memoryTypeBits,
        })
    }
}

/// What memory is allocated with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemorySpec {
    /// Its size in bytes.
    pub size: u64,
    /// The memory type's index.
    pub memory_type: u32,
    /// The exports it may give.
    pub exports: Exports,
    /// Whether it is mapped into the process for its life (the type must be host-visible).
    pub mapped: bool,
}

/// The allocation a [`Memory`] counts.
pub(crate) struct Allocated<W: World> {
    raw: NonNull<abi::VkDeviceMemory_T>,
    device: Device<W>,
    size: u64,
    memory_type: u32,
    properties: Properties,
    exports: Exports,
    mapped: Option<NonNull<u8>>,
}

// SAFETY: memory may be used from any thread; `Allocated` is reached only through its `Counted`,
// which shares it read-only and undoes it once. The mapping's address is only handed out.
unsafe impl<W: World> Send for Allocated<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Allocated<W> {}

impl<W: World> Undo for Allocated<W> {
    const WHAT: &str = "VkDeviceMemory";
    type World = W;
    fn world(&self) -> &W {
        self.device.world()
    }
    fn undo(&mut self) -> Undone {
        let (device, memory) = (self.device.as_ptr(), self.raw.as_ptr());
        let rows = self.device.rows();
        if self.mapped.is_some() {
            // SAFETY: the memory is mapped, by this value, once.
            unsafe { rows.always().vkUnmapMemory(device, memory) };
        }
        // SAFETY: the memory was this value's and its last count is going; its device is live
        // (this value holds a count).
        unsafe { rows.always().vkFreeMemory(device, memory, ptr::null()) };
        self.device.give_back_allocation();
        Undone::Done
    }
}

/// Device memory, owned and counted: unmapped if mapped, then freed (`vkFreeMemory`) when its
/// last count is dropped. It holds a count of its device.
pub struct Memory<W: World> {
    counted: Counted<Allocated<W>>,
}

impl<W: World> Clone for Memory<W> {
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

/// The refusal of creation `entry`, with the spec back.
fn refused<S, T>(entry: &'static str, spec: S, why: Refusal) -> Result<T, CreateError<S>> {
    Err(CreateError::new(entry, spec, why))
}

impl<W: World> Memory<W> {
    /// Allocates memory (`vkAllocateMemory`), asking for its exports, and maps it if asked.
    ///
    /// # Errors
    ///
    /// The spec back, with, before any call: `NoMemoryType` for an index past the device's
    /// types, a protected or device-coherent type, or `mapped` on a type that is not
    /// host-visible; `Empty` for a size of zero; `TooLarge` past the device's
    /// largest allocation or the size of the type's heap; `TooMany` with
    /// `maxMemoryAllocationCount` allocations live on the device; `NotEnabled` for an export whose extension the device was not made
    /// with; `NotExportable` for exports the device does not offer for a storage buffer,
    /// together, to an allocation that is not dedicated;
    /// `Forked`. Then the library's refusal (`ERROR_OUT_OF_DEVICE_MEMORY`), the allocation's or
    /// the map's (the memory is freed).
    pub fn new(device: &Device<W>, spec: MemorySpec) -> Result<Self, CreateError<MemorySpec>> {
        let entry = vkAllocateMemory::ENTRY;
        let Some(creator) = Creator::over(device.world(), [device.creator()]) else {
            return refused(entry, spec, Refusal::Forked);
        };
        let facts = device.physical().facts();
        let Some(kind) = facts.memory_types.get(spec.memory_type) else {
            return refused(entry, spec, Refusal::NoMemoryType);
        };
        // Protected and AMD device-coherent or uncached types need features no device here
        // is made with.
        if kind.properties.bits() & !KNOWN_PROPERTIES != 0 {
            return refused(entry, spec, Refusal::NoMemoryType);
        }
        if spec.size == 0 {
            return refused(entry, spec, Refusal::Empty);
        }
        if spec.mapped && !kind.properties.contains(Properties::HOST_VISIBLE) {
            return refused(entry, spec, Refusal::NoMemoryType);
        }
        if spec.size > facts.max_allocation {
            let most = facts.max_allocation;
            return refused(entry, spec, Refusal::TooLarge { most });
        }
        let ext = device.extensions();
        if spec.exports.contains(Exports::OPAQUE_FD) && !ext.memory_fd {
            return refused(entry, spec, Refusal::NotEnabled(MEMORY_FD));
        }
        if spec.exports.contains(Exports::DMA_BUF) && !ext.dma_buf {
            return refused(entry, spec, Refusal::NotEnabled(DMA_BUF));
        }
        if !exportable(device, spec.exports) {
            return refused(entry, spec, Refusal::NotExportable);
        }
        let export = abi::VkExportMemoryAllocateInfo {
            handleTypes: spec.exports.handle_types(),
            ..abi::VkExportMemoryAllocateInfo::new()
        };
        let info = abi::VkMemoryAllocateInfo {
            pNext: if spec.exports == Exports::empty() {
                ptr::null()
            } else {
                (&raw const export).cast()
            },
            allocationSize: spec.size,
            memoryTypeIndex: spec.memory_type,
            ..abi::VkMemoryAllocateInfo::new()
        };
        // SAFETY: the type index and size were checked against the device's facts, the exports
        // against what it offers and was made with; the structures are live for the call.
        let raw = match unsafe { allocate(device, &info) } {
            Ok(raw) => raw,
            Err(why) => return refused(entry, spec, why),
        };
        let mut allocated = Allocated {
            raw,
            device: device.clone(),
            size: spec.size,
            memory_type: spec.memory_type,
            properties: kind.properties,
            exports: spec.exports,
            mapped: None,
        };
        if spec.mapped {
            let mut at: *mut c_void = ptr::null_mut();
            // SAFETY: the memory is live and host-visible, mapped once, whole; `at` is valid
            // for the write; the undo unmaps it.
            let answer = unsafe {
                device.rows().vkMapMemory(
                    device.as_ptr(),
                    raw.as_ptr(),
                    0,
                    abi::VK_WHOLE_SIZE,
                    abi::VkMemoryMapFlags::empty(),
                    &raw mut at,
                )
            };
            if let Err(e) = check(vkMapMemory::ENTRY, answer) {
                allocated.undo();
                return refused(vkMapMemory::ENTRY, spec, e.error().clone());
            }
            allocated.mapped = NonNull::new(at.cast());
        }
        Ok(Self {
            counted: Counted::with_creator(allocated, creator),
        })
    }

    /// Allocates memory for `image` alone, as the lowest type it may use that has `wanted`, with
    /// `exports`.
    ///
    /// # Errors
    ///
    /// `NoMemoryType`, `TooLarge`, `TooMany`, `Forked`, or the library's refusal.
    ///
    /// # Safety
    ///
    /// `image` is live, of `device`, bound to no memory, and made to be exported as every one of
    /// `exports`, which the device offers for it together and was made with the extensions of.
    pub(crate) unsafe fn for_image(
        device: &Device<W>,
        image: abi::VkImage,
        exports: Exports,
        wanted: Properties,
    ) -> Result<Self, CallError> {
        let refuse = |why| CallError::new(vkAllocateMemory::ENTRY, why);
        let Some(creator) = Creator::over(device.world(), [device.creator()]) else {
            return Err(refuse(Refusal::Forked));
        };
        let asked = abi::VkImageMemoryRequirementsInfo2 {
            image,
            ..abi::VkImageMemoryRequirementsInfo2::new()
        };
        let mut answer = abi::VkMemoryRequirements2::new();
        // SAFETY: the caller's contract; the structures are live for the call.
        unsafe {
            device.rows().vkGetImageMemoryRequirements2(
                device.as_ptr(),
                &raw const asked,
                &raw mut answer,
            );
        }
        let needs = answer.memoryRequirements;
        let facts = device.physical().facts();
        let kind = facts
            .memory_types
            .first(needs.memoryTypeBits, wanted)
            .and_then(|i| Some((i, facts.memory_types.get(i)?.properties)))
            .filter(|(_, properties)| properties.bits() & !KNOWN_PROPERTIES == 0);
        let Some((memory_type, properties)) = kind else {
            return Err(refuse(Refusal::NoMemoryType));
        };
        if needs.size > facts.max_allocation {
            let most = facts.max_allocation;
            return Err(refuse(Refusal::TooLarge { most }));
        }
        let dedicated = abi::VkMemoryDedicatedAllocateInfo {
            image,
            ..abi::VkMemoryDedicatedAllocateInfo::new()
        };
        let export = abi::VkExportMemoryAllocateInfo {
            pNext: (&raw const dedicated).cast(),
            handleTypes: exports.handle_types(),
            ..abi::VkExportMemoryAllocateInfo::new()
        };
        let info = abi::VkMemoryAllocateInfo {
            pNext: (&raw const export).cast(),
            allocationSize: needs.size,
            memoryTypeIndex: memory_type,
            ..abi::VkMemoryAllocateInfo::new()
        };
        // SAFETY: the size and type are the image's own requirements, and the memory is for it
        // alone; the caller answers for the exports; the structures are live for the call.
        let raw = unsafe { allocate(device, &info) }.map_err(refuse)?;
        Ok(Self {
            counted: Counted::with_creator(
                Allocated {
                    raw,
                    device: device.clone(),
                    size: needs.size,
                    memory_type,
                    properties,
                    exports,
                    mapped: None,
                },
                creator,
            ),
        })
    }

    /// Exports the memory as an opaque descriptor (`vkGetMemoryFdKHR`), adopted into the
    /// world: a new descriptor each call, which keeps the allocation alive until it closes.
    ///
    /// # Errors
    ///
    /// `NotExportable` where the memory was not allocated to export it, before any call;
    /// `Forked`; the library's refusal; `Unadopted` (the descriptor is closed).
    pub fn export_opaque_fd(&self) -> Result<OpaqueFd<FdOf<W>>, CallError> {
        self.export(Exports::OPAQUE_FD).map(OpaqueFd::new)
    }

    /// Exports the memory as a dma-buf of its size (`vkGetMemoryFdKHR`), adopted into the
    /// world.
    ///
    /// # Errors
    ///
    /// As [`export_opaque_fd`](Self::export_opaque_fd).
    pub fn export_dma_buf(&self) -> Result<DmaBuf<FdOf<W>>, CallError> {
        let size = usize::try_from(self.counted.size).unwrap_or(usize::MAX);
        self.export(Exports::DMA_BUF)
            .map(|fd| DmaBuf::from_exported(fd, size))
    }

    fn export(&self, export: Exports) -> Result<FdOf<W>, CallError> {
        let entry = vkGetMemoryFdKHR::ENTRY;
        let allocated = &*self.counted;
        if !allocated.exports.contains(export) {
            return Err(CallError::new(entry, Refusal::NotExportable));
        }
        let device = &allocated.device;
        if !self.counted.creator().is_current(device.world()) {
            return Err(CallError::new(entry, Refusal::Forked));
        }
        let Some(get) = device.rows().offered::<vkGetMemoryFdKHR>() else {
            return Err(CallError::new(entry, Refusal::NotEnabled(MEMORY_FD)));
        };
        let info = abi::VkMemoryGetFdInfoKHR {
            memory: allocated.raw.as_ptr(),
            handleType: export.handle_types(),
            ..abi::VkMemoryGetFdInfoKHR::new()
        };
        let mut fd = -1;
        // SAFETY: the memory is live and was allocated to export this handle type; `fd` is
        // valid for the write.
        let code = unsafe { get.vkGetMemoryFdKHR(device.as_ptr(), &raw const info, &raw mut fd) };
        check(entry, code)?;
        if fd < 0 {
            // Success with no descriptor: a driver's fault, refused rather than adopted.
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
            .map_err(|back| CallError::new(entry, Refusal::Unadopted(back.error.kind())))
    }

    /// The handle as C takes it; never null. Never pass it to `vkFreeMemory`.
    #[must_use]
    pub fn as_ptr(&self) -> abi::VkDeviceMemory {
        self.counted.raw.as_ptr()
    }

    /// Its size in bytes.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.counted.size
    }

    /// Never: an allocation has at least one byte.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.counted.size == 0
    }

    /// Its memory type's index.
    #[must_use]
    pub fn memory_type(&self) -> u32 {
        self.counted.memory_type
    }

    /// Its memory type's properties.
    #[must_use]
    pub fn properties(&self) -> Properties {
        self.counted.properties
    }

    /// What the CPU's caches do with its host mapping.
    #[must_use]
    pub fn caching(&self) -> Caching {
        if self.counted.properties.contains(Properties::HOST_CACHED) {
            Caching::Cached
        } else {
            Caching::Uncached
        }
    }

    /// The exports it was allocated to give.
    #[must_use]
    pub fn exports(&self) -> Exports {
        self.counted.exports
    }

    /// Its host address, where it was allocated mapped: valid until its last count is
    /// dropped. What may be read or written through it, and when, is ordered by the caller
    /// against the device.
    #[must_use]
    pub fn mapped(&self) -> Option<NonNull<u8>> {
        self.counted.mapped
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

    /// Frees the memory now, if this is its last count.
    ///
    /// # Errors
    ///
    /// The memory back, with `Shared` while a clone holds a count, or `Forked` in a process
    /// that did not make it (no call is made).
    pub fn free(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|allocated| {
                allocated.undo();
                Ok(())
            })
            .map_err(|(counted, why)| DestroyError::of(&why, counted, |counted| Self { counted }))
    }
}

impl<W: World> fmt::Debug for Memory<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Memory")
            .field("raw", &self.as_ptr())
            .field("size", &self.len())
            .field("memory_type", &self.memory_type())
            .field("properties", &self.properties())
            .finish_non_exhaustive()
    }
}

/// The memory property bits this crate allocates from: `DEVICE_LOCAL` (1), `HOST_VISIBLE` (2),
/// `HOST_COHERENT` (4), `HOST_CACHED` (8), `LAZILY_ALLOCATED` (16). Any other (`PROTECTED`,
/// AMD's `DEVICE_COHERENT` and `DEVICE_UNCACHED`, a bit a newer driver adds) is behind a
/// feature no device here is made with.
const KNOWN_PROPERTIES: u32 = 1 | 2 | 4 | 8 | 16;

/// The buffer usage bits of Vulkan 1.3's core that need no feature: transfer source and
/// destination, uniform and storage texel, uniform, storage, index, vertex and indirect.
const KNOWN_USAGE: u32 = 0x1ff;

/// Whether the device offers every export of `exports` for a storage buffer.
fn exportable<W: World>(device: &Device<W>, exports: Exports) -> bool {
    exportable_for(device, exports, BufferUse::storage().usage)
}

/// Whether the device offers every export of `exports` for a buffer of `usage`, together
/// (each one's `compatibleHandleTypes` names the rest), and none only to a dedicated
/// allocation, which this crate never makes.
fn exportable_for<W: World>(
    device: &Device<W>,
    exports: Exports,
    usage: abi::VkBufferUsageFlags,
) -> bool {
    let asked = exports.handle_types();
    [Exports::OPAQUE_FD, Exports::DMA_BUF]
        .into_iter()
        .filter(|&e| exports.contains(e))
        .all(|e| {
            let info = abi::VkPhysicalDeviceExternalBufferInfo {
                usage,
                handleType: e.handle_types(),
                ..abi::VkPhysicalDeviceExternalBufferInfo::new()
            };
            let mut props = abi::VkExternalBufferProperties::new();
            let physical = device.physical();
            // SAFETY: the physical device is live (its instance count is held); the structures
            // are live for the call.
            unsafe {
                physical
                    .instance()
                    .rows()
                    .vkGetPhysicalDeviceExternalBufferProperties(
                        physical.as_ptr(),
                        &raw const info,
                        &raw mut props,
                    );
            }
            let answer = props.externalMemoryProperties;
            answer
                .externalMemoryFeatures
                .contains(abi::VkExternalMemoryFeatureFlags::EXPORTABLE_BIT)
                && !answer
                    .externalMemoryFeatures
                    .contains(abi::VkExternalMemoryFeatureFlags::DEDICATED_ONLY_BIT)
                && answer.compatibleHandleTypes.contains(asked)
        })
}

/// Allocates as `info` says.
///
/// # Safety
///
/// `info` is valid usage for the device, and every pointer it holds live for the call.
unsafe fn allocate<W: World>(
    device: &Device<W>,
    info: &abi::VkMemoryAllocateInfo,
) -> Result<NonNull<abi::VkDeviceMemory_T>, Refusal> {
    let facts = device.physical().facts();
    let heap = facts
        .memory_types
        .get(info.memoryTypeIndex)
        .and_then(|t| facts.heaps.get(t.heap as usize));
    let Some(heap) = heap else {
        return Err(Refusal::NoMemoryType);
    };
    if info.allocationSize > heap.size {
        return Err(Refusal::TooLarge { most: heap.size });
    }
    if !device.take_allocation() {
        let most = facts.max_allocations;
        return Err(Refusal::TooMany { most });
    }
    let mut raw: abi::VkDeviceMemory = ptr::null_mut();
    // SAFETY: the caller's contract; the device is live; `raw` is valid for the write; the
    // memory is freed once, by the undo of the owner made from it, which gives the count back.
    let code = unsafe {
        device
            .rows()
            .vkAllocateMemory(device.as_ptr(), info, ptr::null(), &raw mut raw)
    };
    let made = if code.failed() {
        Err(Refusal::Vulkan(code))
    } else {
        NonNull::new(raw).ok_or(Refusal::Vulkan(abi::VkResult::ERROR_INITIALIZATION_FAILED))
    };
    if made.is_err() {
        device.give_back_allocation();
    }
    made
}
