// Copyright 2015-2026 The Khronos Group Inc.
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Memory: allocation, export and import, buffers and their requirements: transcribed from
//! `vk.xml` 1.4.341.

#![expect(
    missing_docs,
    reason = "each field and constant keeps the specification's name, and its meaning is the specification's"
)]

use core::ffi::{c_int, c_void};

use super::*; // the C types of the other groups, by their C names

devlib::abi! {
    /// How memory is mapped; zero.
    #[abi(c = "VkMemoryMapFlags", flags, prefix = "VK_MEMORY_MAP_")]
    #[repr(transparent)]
    pub struct VkMemoryMapFlags(pub u32);

    /// The kinds of handle memory leaves or arrives as.
    #[abi(c = "VkExternalMemoryHandleTypeFlags", flags, prefix = "VK_EXTERNAL_MEMORY_HANDLE_TYPE_")]
    #[repr(transparent)]
    pub struct VkExternalMemoryHandleTypeFlags(pub u32);

    impl VkExternalMemoryHandleTypeFlags {
        pub const OPAQUE_FD_BIT: Self = Self(1);
        pub const OPAQUE_WIN32_BIT: Self = Self(2);
        pub const OPAQUE_WIN32_KMT_BIT: Self = Self(4);
        pub const D3D11_TEXTURE_BIT: Self = Self(8);
        pub const D3D11_TEXTURE_KMT_BIT: Self = Self(16);
        pub const D3D12_HEAP_BIT: Self = Self(32);
        pub const D3D12_RESOURCE_BIT: Self = Self(64);
        pub const HOST_ALLOCATION_BIT_EXT: Self = Self(128);
        pub const HOST_MAPPED_FOREIGN_MEMORY_BIT_EXT: Self = Self(256);
        pub const DMA_BUF_BIT_EXT: Self = Self(512);
    }

    /// What a kind of handle can do for memory.
    #[abi(c = "VkExternalMemoryFeatureFlags", flags, prefix = "VK_EXTERNAL_MEMORY_FEATURE_")]
    #[repr(transparent)]
    pub struct VkExternalMemoryFeatureFlags(pub u32);

    impl VkExternalMemoryFeatureFlags {
        pub const DEDICATED_ONLY_BIT: Self = Self(1);
        pub const EXPORTABLE_BIT: Self = Self(2);
        pub const IMPORTABLE_BIT: Self = Self(4);
    }

    /// What a buffer is used for.
    #[abi(c = "VkBufferUsageFlags", flags, prefix = "VK_BUFFER_USAGE_")]
    #[repr(transparent)]
    pub struct VkBufferUsageFlags(pub u32);

    impl VkBufferUsageFlags {
        pub const TRANSFER_SRC_BIT: Self = Self(1);
        pub const TRANSFER_DST_BIT: Self = Self(2);
        pub const UNIFORM_TEXEL_BUFFER_BIT: Self = Self(4);
        pub const STORAGE_TEXEL_BUFFER_BIT: Self = Self(8);
        pub const UNIFORM_BUFFER_BIT: Self = Self(16);
        pub const STORAGE_BUFFER_BIT: Self = Self(32);
        pub const INDEX_BUFFER_BIT: Self = Self(64);
        pub const VERTEX_BUFFER_BIT: Self = Self(128);
        pub const INDIRECT_BUFFER_BIT: Self = Self(256);
        pub const SHADER_DEVICE_ADDRESS_BIT: Self = Self(131072);
    }

    /// How a buffer is made; this crate asks for none.
    #[abi(c = "VkBufferCreateFlags", flags, prefix = "VK_BUFFER_CREATE_")]
    #[repr(transparent)]
    pub struct VkBufferCreateFlags(pub u32);

    impl VkBufferCreateFlags {
        pub const SPARSE_BINDING_BIT: Self = Self(1);
        pub const SPARSE_RESIDENCY_BIT: Self = Self(2);
        pub const SPARSE_ALIASED_BIT: Self = Self(4);
        pub const PROTECTED_BIT: Self = Self(8);
        pub const DEVICE_ADDRESS_CAPTURE_REPLAY_BIT: Self = Self(16);
    }

    /// Whether a resource belongs to one queue family at a time.
    #[abi(c = "VkSharingMode", prefix = "VK_SHARING_MODE_")]
    #[repr(transparent)]
    pub struct VkSharingMode(pub c_int);

    impl VkSharingMode {
        pub const EXCLUSIVE: Self = Self(0);
        pub const CONCURRENT: Self = Self(1);
    }

    /// What `vkAllocateMemory` allocates.
    #[abi(c = "VkMemoryAllocateInfo")]
    #[repr(C)]
    pub struct VkMemoryAllocateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        /// Size of memory allocation.
        pub allocationSize: VkDeviceSize,
        /// Index of the of the memory type to allocate from.
        pub memoryTypeIndex: u32,
    }

    /// The handle types an allocation may be exported as.
    #[abi(c = "VkExportMemoryAllocateInfo")]
    #[repr(C)]
    pub struct VkExportMemoryAllocateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub handleTypes: VkExternalMemoryHandleTypeFlags,
    }

    /// A descriptor an allocation imports.
    #[abi(c = "VkImportMemoryFdInfoKHR")]
    #[repr(C)]
    pub struct VkImportMemoryFdInfoKHR {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub handleType: VkExternalMemoryHandleTypeFlags,
        pub fd: c_int,
    }

    /// Host pages an allocation imports.
    #[abi(c = "VkImportMemoryHostPointerInfoEXT")]
    #[repr(C)]
    pub struct VkImportMemoryHostPointerInfoEXT {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub handleType: VkExternalMemoryHandleTypeFlags,
        pub pHostPointer: *mut c_void,
    }

    /// Which allocation `vkGetMemoryFdKHR` exports, and as what.
    #[abi(c = "VkMemoryGetFdInfoKHR")]
    #[repr(C)]
    pub struct VkMemoryGetFdInfoKHR {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub memory: VkDeviceMemory,
        pub handleType: VkExternalMemoryHandleTypeFlags,
    }

    /// The memory types a descriptor may be imported as.
    #[abi(c = "VkMemoryFdPropertiesKHR")]
    #[repr(C)]
    pub struct VkMemoryFdPropertiesKHR {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub memoryTypeBits: u32,
    }

    /// The memory types a host pointer may be imported as.
    #[abi(c = "VkMemoryHostPointerPropertiesEXT")]
    #[repr(C)]
    pub struct VkMemoryHostPointerPropertiesEXT {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub memoryTypeBits: u32,
    }

    /// What `vkCreateBuffer` makes.
    #[abi(c = "VkBufferCreateInfo")]
    #[repr(C)]
    pub struct VkBufferCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        /// Buffer creation flags.
        pub flags: VkBufferCreateFlags,
        /// Specified in bytes.
        pub size: VkDeviceSize,
        /// Buffer usage flags.
        pub usage: VkBufferUsageFlags,
        pub sharingMode: VkSharingMode,
        pub queueFamilyIndexCount: u32,
        pub pQueueFamilyIndices: *const u32,
    }

    /// The handle types a buffer's memory may be exported or imported as.
    #[abi(c = "VkExternalMemoryBufferCreateInfo")]
    #[repr(C)]
    pub struct VkExternalMemoryBufferCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub handleTypes: VkExternalMemoryHandleTypeFlags,
    }

    /// A buffer to ask the memory requirements of, without making it.
    #[abi(c = "VkDeviceBufferMemoryRequirements")]
    #[repr(C)]
    pub struct VkDeviceBufferMemoryRequirements {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub pCreateInfo: *const VkBufferCreateInfo,
    }

    /// A resource's size, alignment and the memory types it may use.
    #[abi(c = "VkMemoryRequirements")]
    #[repr(C)]
    pub struct VkMemoryRequirements {
        /// Specified in bytes.
        pub size: VkDeviceSize,
        /// Specified in bytes.
        pub alignment: VkDeviceSize,
        /// Bitmask of the allowed memory type indices into memoryTypes[] for this object.
        pub memoryTypeBits: u32,
    }

    /// [`VkMemoryRequirements`], with a chain of further answers.
    #[abi(c = "VkMemoryRequirements2")]
    #[repr(C)]
    pub struct VkMemoryRequirements2 {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub memoryRequirements: VkMemoryRequirements,
    }

    /// Which memory a buffer is bound to, and where.
    #[abi(c = "VkBindBufferMemoryInfo")]
    #[repr(C)]
    pub struct VkBindBufferMemoryInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub buffer: VkBuffer,
        pub memory: VkDeviceMemory,
        pub memoryOffset: VkDeviceSize,
    }

    /// A buffer use and handle type to ask about.
    #[abi(c = "VkPhysicalDeviceExternalBufferInfo")]
    #[repr(C)]
    pub struct VkPhysicalDeviceExternalBufferInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkBufferCreateFlags,
        pub usage: VkBufferUsageFlags,
        pub handleType: VkExternalMemoryHandleTypeFlags,
    }

    /// What a handle type can do for memory, and what it is compatible with.
    #[abi(c = "VkExternalMemoryProperties")]
    #[repr(C)]
    pub struct VkExternalMemoryProperties {
        pub externalMemoryFeatures: VkExternalMemoryFeatureFlags,
        pub exportFromImportedHandleTypes: VkExternalMemoryHandleTypeFlags,
        pub compatibleHandleTypes: VkExternalMemoryHandleTypeFlags,
    }

    /// [`VkExternalMemoryProperties`] for a buffer.
    #[abi(c = "VkExternalBufferProperties")]
    #[repr(C)]
    pub struct VkExternalBufferProperties {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub externalMemoryProperties: VkExternalMemoryProperties,
    }
}

impl VkMemoryAllocateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkMemoryAllocateInfo { field, ..VkMemoryAllocateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::MEMORY_ALLOCATE_INFO,
            ..Self::default()
        }
    }
}

impl VkExportMemoryAllocateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkExportMemoryAllocateInfo { field, ..VkExportMemoryAllocateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::EXPORT_MEMORY_ALLOCATE_INFO,
            ..Self::default()
        }
    }
}

impl VkImportMemoryFdInfoKHR {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkImportMemoryFdInfoKHR { field, ..VkImportMemoryFdInfoKHR::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::IMPORT_MEMORY_FD_INFO_KHR,
            ..Self::default()
        }
    }
}

impl VkImportMemoryHostPointerInfoEXT {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkImportMemoryHostPointerInfoEXT { field, ..VkImportMemoryHostPointerInfoEXT::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::IMPORT_MEMORY_HOST_POINTER_INFO_EXT,
            ..Self::default()
        }
    }
}

impl VkMemoryGetFdInfoKHR {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkMemoryGetFdInfoKHR { field, ..VkMemoryGetFdInfoKHR::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::MEMORY_GET_FD_INFO_KHR,
            ..Self::default()
        }
    }
}

impl VkMemoryFdPropertiesKHR {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkMemoryFdPropertiesKHR { field, ..VkMemoryFdPropertiesKHR::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::MEMORY_FD_PROPERTIES_KHR,
            ..Self::default()
        }
    }
}

impl VkMemoryHostPointerPropertiesEXT {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkMemoryHostPointerPropertiesEXT { field, ..VkMemoryHostPointerPropertiesEXT::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::MEMORY_HOST_POINTER_PROPERTIES_EXT,
            ..Self::default()
        }
    }
}

impl VkBufferCreateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkBufferCreateInfo { field, ..VkBufferCreateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::BUFFER_CREATE_INFO,
            ..Self::default()
        }
    }
}

impl VkExternalMemoryBufferCreateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkExternalMemoryBufferCreateInfo { field, ..VkExternalMemoryBufferCreateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::EXTERNAL_MEMORY_BUFFER_CREATE_INFO,
            ..Self::default()
        }
    }
}

impl VkDeviceBufferMemoryRequirements {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkDeviceBufferMemoryRequirements { field, ..VkDeviceBufferMemoryRequirements::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::DEVICE_BUFFER_MEMORY_REQUIREMENTS,
            ..Self::default()
        }
    }
}

impl VkMemoryRequirements2 {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkMemoryRequirements2 { field, ..VkMemoryRequirements2::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::MEMORY_REQUIREMENTS_2,
            ..Self::default()
        }
    }
}

impl VkBindBufferMemoryInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkBindBufferMemoryInfo { field, ..VkBindBufferMemoryInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::BIND_BUFFER_MEMORY_INFO,
            ..Self::default()
        }
    }
}

impl VkPhysicalDeviceExternalBufferInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkPhysicalDeviceExternalBufferInfo { field, ..VkPhysicalDeviceExternalBufferInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::PHYSICAL_DEVICE_EXTERNAL_BUFFER_INFO,
            ..Self::default()
        }
    }
}

impl VkExternalBufferProperties {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkExternalBufferProperties { field, ..VkExternalBufferProperties::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::EXTERNAL_BUFFER_PROPERTIES,
            ..Self::default()
        }
    }
}
