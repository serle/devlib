//! A physical device, chosen by its UUID ([`Select`]), and what it answers ([`Facts`]).

use core::ffi::CStr;
use core::fmt;
use core::ops::BitOr;
use core::ptr;
use std::ffi::CString;
use std::sync::Arc;

use devlib::Version;
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::vkEnumeratePhysicalDevices;
use crate::error::{CallError, Refusal, check};
use crate::instance::{Instance, Rows};
use crate::library::unpack;

/// A device's or a driver's 16-byte UUID: `deviceUUID` names one GPU across processes and
/// boots, and is the bytes another API reports for the same GPU when it promises to share
/// with Vulkan.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Uuid(pub [u8; 16]);

/// The bytes in 8-4-4-4-12 hex.
impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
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

/// Which physical device [`PhysicalDevice::select`] answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    /// The device whose `deviceUUID` is these bytes: the way to name a GPU.
    Uuid(Uuid),
    /// The device at this place in the loader's list. The order is the loader's and its
    /// layers', and may change between runs: for a program that lists the devices itself.
    Index(u32),
}

/// What a memory type is: where it lives and how the host sees it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Properties(u32);

impl Properties {
    /// In the device's own memory.
    pub const DEVICE_LOCAL: Self = Self(1);
    /// The host can map it.
    pub const HOST_VISIBLE: Self = Self(2);
    /// The host's writes and the device's need no flush or invalidate.
    pub const HOST_COHERENT: Self = Self(4);
    /// The host's mapping is cached by the CPU.
    pub const HOST_CACHED: Self = Self(8);
    /// Committed only as the device uses it.
    pub const LAZILY_ALLOCATED: Self = Self(16);
    /// Protected memory.
    pub const PROTECTED: Self = Self(32);

    /// No property.
    #[must_use]
    pub const fn empty() -> Self {
        Self(0)
    }

    /// Whether every property of `other` is one of these.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// The bits, as `VkMemoryPropertyFlags`.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    pub(crate) const fn from_flags(flags: abi::VkMemoryPropertyFlags) -> Self {
        Self(flags.0)
    }
}

impl BitOr for Properties {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl fmt::Debug for Properties {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = [
            (Self::DEVICE_LOCAL, "DEVICE_LOCAL"),
            (Self::HOST_VISIBLE, "HOST_VISIBLE"),
            (Self::HOST_COHERENT, "HOST_COHERENT"),
            (Self::HOST_CACHED, "HOST_CACHED"),
            (Self::LAZILY_ALLOCATED, "LAZILY_ALLOCATED"),
            (Self::PROTECTED, "PROTECTED"),
        ];
        let set: Vec<&str> = names
            .iter()
            .filter(|(p, _)| self.contains(*p))
            .map(|(_, n)| *n)
            .collect();
        write!(
            f,
            "{}",
            if set.is_empty() {
                "empty".to_owned()
            } else {
                set.join(" | ")
            }
        )
    }
}

/// One memory type: its heap and its properties.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryType {
    /// The heap it allocates from.
    pub heap: u32,
    /// What it is.
    pub properties: Properties,
}

/// A physical device's memory types, in index order.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct MemoryTypes(pub Vec<MemoryType>);

impl MemoryTypes {
    /// The lowest index among `bits` (bit `i` for type `i`, as a requirement's
    /// `memoryTypeBits` gives it) whose properties include every one of `wanted`.
    #[must_use]
    pub fn first(&self, bits: u32, wanted: Properties) -> Option<u32> {
        (0_u32..32).filter(|i| bits & (1 << i) != 0).find(|&i| {
            self.0
                .get(i as usize)
                .is_some_and(|t| t.properties.contains(wanted))
        })
    }

    /// The type at `index`.
    #[must_use]
    pub fn get(&self, index: u32) -> Option<&MemoryType> {
        self.0.get(index as usize)
    }
}

/// One memory heap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Heap {
    /// Its size in bytes.
    pub size: u64,
    /// Whether it is the device's own memory.
    pub device_local: bool,
}

/// One queue family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueFamily {
    /// What its queues do.
    pub flags: abi::VkQueueFlags,
    /// How many queues it has.
    pub count: u32,
}

/// Which semaphore exports the device offers, each both exported and imported.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SemaphoreExports {
    /// A timeline as an opaque descriptor.
    pub timeline_opaque_fd: bool,
    /// A timeline as a sync file (no driver offers it: a sync file has no counter).
    pub timeline_sync_fd: bool,
    /// A binary semaphore as an opaque descriptor.
    pub binary_opaque_fd: bool,
    /// A binary semaphore as a sync file.
    pub binary_sync_fd: bool,
    /// Whether one binary semaphore may be made exportable as both (each type's
    /// `compatibleHandleTypes` names the other).
    pub binary_both: bool,
}

/// What a physical device answers, read once at [`PhysicalDevice::select`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Facts {
    /// Its API version.
    pub api: Version,
    /// The driver's version, packed as its vendor packs it.
    pub driver_version: u32,
    /// Its name (`NVIDIA RTX A1000 Laptop GPU`, `llvmpipe (LLVM ..)`).
    pub name: String,
    /// The device's UUID.
    pub device_uuid: Uuid,
    /// The driver's UUID: two devices share memory only with equal device and driver UUIDs.
    pub driver_uuid: Uuid,
    /// The memory types.
    pub memory_types: MemoryTypes,
    /// The heaps.
    pub heaps: Vec<Heap>,
    /// The largest single allocation, in bytes.
    pub max_allocation: u64,
    /// How many allocations may be live on a device at once (`maxMemoryAllocationCount`),
    /// imports included.
    pub max_allocations: u32,
    /// The alignment of a storage buffer's offset.
    pub min_storage_offset_alignment: u64,
    /// The alignment a host pointer import needs; 0 where `VK_EXT_external_memory_host` is not
    /// offered.
    pub min_imported_host_pointer_alignment: u64,
    /// The queue families, in index order.
    pub queue_families: Vec<QueueFamily>,
    /// The device extensions offered.
    pub extensions: Vec<CString>,
    /// The semaphore exports offered.
    pub semaphore_exports: SemaphoreExports,
    /// Whether the memory model has device scope (`vulkanMemoryModelDeviceScope`): the widest
    /// scope Vulkan has. No scope orders a shader against the host or a card.
    pub memory_model_device_scope: bool,
}

impl Facts {
    /// Whether the device offers the extension.
    #[must_use]
    pub fn offers(&self, extension: &CStr) -> bool {
        self.extensions.iter().any(|e| e.as_c_str() == extension)
    }
}

/// A physical device the instance listed, and its facts. Not an owner: nothing ends it. It
/// holds a count of its instance.
pub struct PhysicalDevice<W: World> {
    pub(crate) instance: Instance<W>,
    pub(crate) raw: abi::VkPhysicalDevice,
    pub(crate) facts: Arc<Facts>,
}

impl<W: World> Clone for PhysicalDevice<W> {
    fn clone(&self) -> Self {
        Self {
            instance: self.instance.clone(),
            raw: self.raw,
            facts: Arc::clone(&self.facts),
        }
    }
}

// SAFETY: a physical device's handle may be used from any thread; the value only reads it.
unsafe impl<W: World> Send for PhysicalDevice<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for PhysicalDevice<W> {}

impl<W: World> PhysicalDevice<W> {
    /// The physical device `select` names, with its facts.
    ///
    /// # Errors
    ///
    /// `NoDevice` where none matches; `TooOld` for one below API 1.3; the enumeration's refusal;
    /// `Forked` in a process that did not make the instance.
    pub fn select(instance: &Instance<W>, select: Select) -> Result<Self, CallError> {
        let entry = vkEnumeratePhysicalDevices::ENTRY;
        let devices = instance.physical_devices()?;
        let rows = instance.rows();
        let found = match select {
            Select::Index(i) => devices.get(i as usize).copied(),
            Select::Uuid(uuid) => devices.into_iter().find(|&d| {
                // SAFETY: `d` is a live physical device of this instance.
                unsafe { identity(rows, d) }.1 == uuid
            }),
        };
        let Some(raw) = found else {
            return Err(CallError::new(entry, Refusal::NoDevice));
        };
        // SAFETY: `raw` is a live physical device of this instance.
        let (api, _) = unsafe { identity(rows, raw) };
        if api < Version::release("1.3") {
            return Err(CallError::new(entry, Refusal::TooOld { api }));
        }
        // SAFETY: as above, and the device is 1.3, so every structure chained is known to it.
        let facts = unsafe { read_facts(rows, raw) }?;
        Ok(Self {
            instance: instance.clone(),
            raw,
            facts: Arc::new(facts),
        })
    }

    /// The handle as C takes it.
    #[must_use]
    pub fn as_ptr(&self) -> abi::VkPhysicalDevice {
        self.raw
    }

    /// What it answered.
    #[must_use]
    pub fn facts(&self) -> &Facts {
        &self.facts
    }

    /// Its instance.
    #[must_use]
    pub fn instance(&self) -> &Instance<W> {
        &self.instance
    }
}

/// The device's API version and UUID.
///
/// # Safety
///
/// `raw` is a live physical device of the instance `rows` was resolved for.
unsafe fn identity<W: World>(rows: &Rows<W>, raw: abi::VkPhysicalDevice) -> (Version, Uuid) {
    let mut id = abi::VkPhysicalDeviceIDProperties::new();
    let mut props = abi::VkPhysicalDeviceProperties2 {
        pNext: (&raw mut id).cast(),
        ..abi::VkPhysicalDeviceProperties2::new()
    };
    // SAFETY: the caller's contract; the chain is one structure every 1.1 device knows.
    unsafe { rows.vkGetPhysicalDeviceProperties2(raw, &raw mut props) };
    (
        unpack(props.properties.apiVersion).unwrap_or(Version::release("0.0.0")),
        Uuid(id.deviceUUID),
    )
}

/// Every fact of `raw`.
///
/// # Safety
///
/// `raw` is a live physical device of API 1.3 or later, of the instance `rows` was resolved
/// for.
unsafe fn read_facts<W: World>(
    rows: &Rows<W>,
    raw: abi::VkPhysicalDevice,
) -> Result<Facts, CallError> {
    // SAFETY: the caller's contract, for each call below.
    let extensions = unsafe { device_extensions(rows, raw) }?;
    let host_pointer = extensions
        .iter()
        .any(|e| e.as_c_str() == c"VK_EXT_external_memory_host");

    let mut host = abi::VkPhysicalDeviceExternalMemoryHostPropertiesEXT::new();
    let mut maintenance = abi::VkPhysicalDeviceMaintenance3Properties::new();
    let mut id = abi::VkPhysicalDeviceIDProperties {
        pNext: (&raw mut maintenance).cast(),
        ..abi::VkPhysicalDeviceIDProperties::new()
    };
    if host_pointer {
        maintenance.pNext = (&raw mut host).cast();
    }
    let mut props = abi::VkPhysicalDeviceProperties2 {
        pNext: (&raw mut id).cast(),
        ..abi::VkPhysicalDeviceProperties2::new()
    };
    // SAFETY: as above; the host structure is chained only where the extension is offered.
    unsafe { rows.vkGetPhysicalDeviceProperties2(raw, &raw mut props) };

    let mut memory = abi::VkPhysicalDeviceMemoryProperties2::new();
    // SAFETY: as above.
    unsafe { rows.vkGetPhysicalDeviceMemoryProperties2(raw, &raw mut memory) };
    let m = &memory.memoryProperties;
    let types = m.memoryTypes[..m.memoryTypeCount.min(32) as usize]
        .iter()
        .map(|t| MemoryType {
            heap: t.heapIndex,
            properties: Properties::from_flags(t.propertyFlags),
        })
        .collect();
    let heaps = m.memoryHeaps[..m.memoryHeapCount.min(16) as usize]
        .iter()
        .map(|h| Heap {
            size: h.size,
            device_local: h.flags.contains(abi::VkMemoryHeapFlags::DEVICE_LOCAL_BIT),
        })
        .collect();

    let mut n = 0_u32;
    // SAFETY: as above; a null array asks only the count.
    unsafe {
        rows.vkGetPhysicalDeviceQueueFamilyProperties2(raw, &raw mut n, ptr::null_mut());
    }
    let mut families = vec![abi::VkQueueFamilyProperties2::new(); n as usize];
    // SAFETY: as above; the array has room for `n`, each with its `sType` written.
    unsafe {
        rows.vkGetPhysicalDeviceQueueFamilyProperties2(raw, &raw mut n, families.as_mut_ptr());
    }
    let queue_families = families
        .iter()
        .take(n as usize)
        .map(|f| QueueFamily {
            flags: f.queueFamilyProperties.queueFlags,
            count: f.queueFamilyProperties.queueCount,
        })
        .collect();

    let mut v12 = abi::VkPhysicalDeviceVulkan12Features::new();
    let mut features = abi::VkPhysicalDeviceFeatures2 {
        pNext: (&raw mut v12).cast(),
        ..abi::VkPhysicalDeviceFeatures2::new()
    };
    // SAFETY: as above; a 1.3 device knows the 1.2 features structure.
    unsafe { rows.vkGetPhysicalDeviceFeatures2(raw, &raw mut features) };

    let p = &props.properties;
    let name = p.deviceName.map(|c| c.to_ne_bytes()[0]);
    let name = CStr::from_bytes_until_nul(&name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(Facts {
        api: unpack(p.apiVersion).unwrap_or(Version::release("0.0.0")),
        driver_version: p.driverVersion,
        name,
        device_uuid: Uuid(id.deviceUUID),
        driver_uuid: Uuid(id.driverUUID),
        memory_types: MemoryTypes(types),
        heaps,
        max_allocation: maintenance.maxMemoryAllocationSize,
        max_allocations: p.limits.maxMemoryAllocationCount,
        min_storage_offset_alignment: p.limits.minStorageBufferOffsetAlignment,
        min_imported_host_pointer_alignment: if host_pointer {
            host.minImportedHostPointerAlignment
        } else {
            0
        },
        queue_families,
        extensions,
        // SAFETY: as above.
        semaphore_exports: unsafe { semaphore_exports(rows, raw) },
        memory_model_device_scope: v12.vulkanMemoryModelDeviceScope != 0,
    })
}

/// The device extensions `raw` offers.
///
/// # Safety
///
/// As [`read_facts`].
unsafe fn device_extensions<W: World>(
    rows: &Rows<W>,
    raw: abi::VkPhysicalDevice,
) -> Result<Vec<CString>, CallError> {
    use crate::catalogue::vkEnumerateDeviceExtensionProperties as Enumerate;
    loop {
        let mut n = 0_u32;
        // SAFETY: the caller's contract; a null array asks only the count.
        let answer = unsafe {
            rows.vkEnumerateDeviceExtensionProperties(raw, ptr::null(), &raw mut n, ptr::null_mut())
        };
        check(Enumerate::ENTRY, answer)?;
        let mut props = vec![abi::VkExtensionProperties::default(); n as usize];
        // SAFETY: as above; the array has room for `n`.
        let answer = unsafe {
            rows.vkEnumerateDeviceExtensionProperties(
                raw,
                ptr::null(),
                &raw mut n,
                props.as_mut_ptr(),
            )
        };
        if check(Enumerate::ENTRY, answer)? == abi::VkResult::INCOMPLETE {
            continue;
        }
        return Ok(props
            .iter()
            .take(n as usize)
            .filter_map(|p| {
                let bytes = p.extensionName.map(|c| c.to_ne_bytes()[0]);
                CStr::from_bytes_until_nul(&bytes).ok().map(CStr::to_owned)
            })
            .collect());
    }
}

/// Which semaphore exports `raw` offers, export and import both.
///
/// # Safety
///
/// As [`read_facts`].
unsafe fn semaphore_exports<W: World>(
    rows: &Rows<W>,
    raw: abi::VkPhysicalDevice,
) -> SemaphoreExports {
    let ask = |kind: abi::VkSemaphoreType, handle: abi::VkExternalSemaphoreHandleTypeFlags| {
        let mut typed = abi::VkSemaphoreTypeCreateInfo {
            semaphoreType: kind,
            ..abi::VkSemaphoreTypeCreateInfo::new()
        };
        let info = abi::VkPhysicalDeviceExternalSemaphoreInfo {
            pNext: (&raw mut typed).cast_const().cast(),
            handleType: handle,
            ..abi::VkPhysicalDeviceExternalSemaphoreInfo::new()
        };
        let mut props = abi::VkExternalSemaphoreProperties::new();
        // SAFETY: the caller's contract; the structures are live for the call.
        unsafe {
            rows.vkGetPhysicalDeviceExternalSemaphoreProperties(
                raw,
                &raw const info,
                &raw mut props,
            );
        };
        let both = abi::VkExternalSemaphoreFeatureFlags::EXPORTABLE_BIT
            | abi::VkExternalSemaphoreFeatureFlags::IMPORTABLE_BIT;
        (
            props.externalSemaphoreFeatures.contains(both),
            props.compatibleHandleTypes,
        )
    };
    let opaque = abi::VkExternalSemaphoreHandleTypeFlags::OPAQUE_FD_BIT;
    let sync = abi::VkExternalSemaphoreHandleTypeFlags::SYNC_FD_BIT;
    let (binary_opaque_fd, opaque_with) = ask(abi::VkSemaphoreType::BINARY, opaque);
    let (binary_sync_fd, sync_with) = ask(abi::VkSemaphoreType::BINARY, sync);
    SemaphoreExports {
        timeline_opaque_fd: ask(abi::VkSemaphoreType::TIMELINE, opaque).0,
        timeline_sync_fd: ask(abi::VkSemaphoreType::TIMELINE, sync).0,
        binary_opaque_fd,
        binary_sync_fd,
        binary_both: binary_opaque_fd
            && binary_sync_fd
            && opaque_with.contains(sync)
            && sync_with.contains(opaque),
    }
}

impl<W: World> fmt::Debug for PhysicalDevice<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PhysicalDevice")
            .field("raw", &self.raw)
            .field("name", &self.facts.name)
            .field("uuid", &self.facts.device_uuid)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::{MemoryType, MemoryTypes, Properties, Uuid};

    #[test]
    fn a_uuid_prints_as_8_4_4_4_12_hex() {
        let uuid = Uuid([
            0x27, 0x71, 0x67, 0x82, 0x4d, 0x84, 0xab, 0xaf, 0x13, 0x92, 0x98, 0xbd, 0x0f, 0x69,
            0x97, 0xc2,
        ]);
        assert_eq!(uuid.to_string(), "27716782-4d84-abaf-1392-98bd0f6997c2");
    }

    #[test]
    fn the_first_type_is_the_lowest_allowed_index_with_every_property() {
        let visible = Properties::HOST_VISIBLE | Properties::HOST_COHERENT;
        let types = MemoryTypes(vec![
            MemoryType {
                heap: 0,
                properties: Properties::DEVICE_LOCAL,
            },
            MemoryType {
                heap: 1,
                properties: visible,
            },
            MemoryType {
                heap: 1,
                properties: visible | Properties::HOST_CACHED,
            },
        ]);
        assert_eq!(types.first(0b111, visible), Some(1));
        assert_eq!(types.first(0b101, visible), Some(2));
        assert_eq!(types.first(0b001, visible), None);
        assert_eq!(
            types.first(0b111, visible | Properties::HOST_CACHED),
            Some(2)
        );
        assert_eq!(format!("{visible:?}"), "HOST_VISIBLE | HOST_COHERENT");
    }
}
