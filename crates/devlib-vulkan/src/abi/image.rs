// Copyright 2015-2026 The Khronos Group Inc.
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Images, their format modifiers, memory and limits: transcribed from `vk.xml` 1.4.341.

#![expect(
    missing_docs,
    reason = "each field and constant keeps the specification's name, and its meaning is the specification's"
)]

use core::ffi::{c_int, c_void};

use super::*; // the C types of the other groups, by their C names

devlib::abi! {
    /// What an image is used for.
    #[abi(c = "VkImageUsageFlags", flags, prefix = "VK_IMAGE_USAGE_")]
    #[repr(transparent)]
    pub struct VkImageUsageFlags(pub u32);

    impl VkImageUsageFlags {
        pub const TRANSFER_SRC_BIT: Self = Self(1);
        pub const TRANSFER_DST_BIT: Self = Self(2);
        pub const SAMPLED_BIT: Self = Self(4);
        pub const STORAGE_BIT: Self = Self(8);
        pub const COLOR_ATTACHMENT_BIT: Self = Self(16);
        pub const DEPTH_STENCIL_ATTACHMENT_BIT: Self = Self(32);
        pub const TRANSIENT_ATTACHMENT_BIT: Self = Self(64);
        pub const INPUT_ATTACHMENT_BIT: Self = Self(128);
    }

    /// How an image is made; this crate asks for none.
    #[abi(c = "VkImageCreateFlags", flags, prefix = "VK_IMAGE_CREATE_")]
    #[repr(transparent)]
    pub struct VkImageCreateFlags(pub u32);

    impl VkImageCreateFlags {
        pub const SPARSE_BINDING_BIT: Self = Self(1);
        pub const SPARSE_RESIDENCY_BIT: Self = Self(2);
        pub const SPARSE_ALIASED_BIT: Self = Self(4);
        pub const MUTABLE_FORMAT_BIT: Self = Self(8);
        pub const CUBE_COMPATIBLE_BIT: Self = Self(16);
        pub const SPLIT_INSTANCE_BIND_REGIONS_BIT: Self = Self(64);
        pub const BLOCK_TEXEL_VIEW_COMPATIBLE_BIT: Self = Self(128);
        pub const EXTENDED_USAGE_BIT: Self = Self(256);
        pub const DISJOINT_BIT: Self = Self(512);
        pub const ALIAS_BIT: Self = Self(1024);
        pub const PROTECTED_BIT: Self = Self(2048);
    }

    /// How an image's texels are arranged in its memory.
    #[abi(c = "VkImageTiling", prefix = "VK_IMAGE_TILING_")]
    #[repr(transparent)]
    pub struct VkImageTiling(pub c_int);

    impl VkImageTiling {
        pub const OPTIMAL: Self = Self(0);
        pub const LINEAR: Self = Self(1);
        pub const DRM_FORMAT_MODIFIER_EXT: Self = Self(1000158000);
    }

    /// How many dimensions an image has: the header's names begin with a digit, which no Rust
    /// name may, so the one this crate makes is [`VK_IMAGE_TYPE_2D`].
    #[abi(c = "VkImageType", prefix = "VK_IMAGE_TYPE_")]
    #[repr(transparent)]
    pub struct VkImageType(pub c_int);

    /// A place in texels, in three dimensions.
    #[abi(c = "VkOffset3D")]
    #[repr(C)]
    pub struct VkOffset3D {
        pub x: i32,
        pub y: i32,
        pub z: i32,
    }

    /// What `vkCreateImage` makes.
    #[abi(c = "VkImageCreateInfo")]
    #[repr(C)]
    pub struct VkImageCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        /// Image creation flags.
        pub flags: VkImageCreateFlags,
        pub imageType: VkImageType,
        pub format: VkFormat,
        pub extent: VkExtent3D,
        pub mipLevels: u32,
        pub arrayLayers: u32,
        pub samples: VkSampleCountFlags,
        pub tiling: VkImageTiling,
        /// Image usage flags.
        pub usage: VkImageUsageFlags,
        pub sharingMode: VkSharingMode,
        pub queueFamilyIndexCount: u32,
        pub pQueueFamilyIndices: *const u32,
        /// Initial image layout for all subresources.
        pub initialLayout: VkImageLayout,
    }

    /// The handle types an image's memory may be exported or imported as.
    #[abi(c = "VkExternalMemoryImageCreateInfo")]
    #[repr(C)]
    pub struct VkExternalMemoryImageCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub handleTypes: VkExternalMemoryHandleTypeFlags,
    }

    /// The format modifiers the driver picks an image's from.
    #[abi(c = "VkImageDrmFormatModifierListCreateInfoEXT")]
    #[repr(C)]
    pub struct VkImageDrmFormatModifierListCreateInfoEXT {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub drmFormatModifierCount: u32,
        pub pDrmFormatModifiers: *const u64,
    }

    /// The format modifier an image was made with.
    #[abi(c = "VkImageDrmFormatModifierPropertiesEXT")]
    #[repr(C)]
    pub struct VkImageDrmFormatModifierPropertiesEXT {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub drmFormatModifier: u64,
    }

    /// The one image or buffer an allocation is for.
    #[abi(c = "VkMemoryDedicatedAllocateInfo")]
    #[repr(C)]
    pub struct VkMemoryDedicatedAllocateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        /// Image that this allocation will be bound to.
        pub image: VkImage,
        /// Buffer that this allocation will be bound to.
        pub buffer: VkBuffer,
    }

    /// An image to ask the memory requirements of.
    #[abi(c = "VkImageMemoryRequirementsInfo2")]
    #[repr(C)]
    pub struct VkImageMemoryRequirementsInfo2 {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub image: VkImage,
    }

    /// Which memory an image is bound to, and where.
    #[abi(c = "VkBindImageMemoryInfo")]
    #[repr(C)]
    pub struct VkBindImageMemoryInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub image: VkImage,
        pub memory: VkDeviceMemory,
        pub memoryOffset: VkDeviceSize,
    }

    /// One aspect of one level and layer of an image.
    #[abi(c = "VkImageSubresource")]
    #[repr(C)]
    pub struct VkImageSubresource {
        pub aspectMask: VkImageAspectFlags,
        pub mipLevel: u32,
        pub arrayLayer: u32,
    }

    /// Where a part of an image lies in its memory.
    #[abi(c = "VkSubresourceLayout")]
    #[repr(C)]
    pub struct VkSubresourceLayout {
        /// Specified in bytes.
        pub offset: VkDeviceSize,
        /// Specified in bytes.
        pub size: VkDeviceSize,
        /// Specified in bytes.
        pub rowPitch: VkDeviceSize,
        /// Specified in bytes.
        pub arrayPitch: VkDeviceSize,
        /// Specified in bytes.
        pub depthPitch: VkDeviceSize,
    }

    /// An image to ask the limits of, without making it.
    #[abi(c = "VkPhysicalDeviceImageFormatInfo2")]
    #[repr(C)]
    pub struct VkPhysicalDeviceImageFormatInfo2 {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub format: VkFormat,
        pub r#type: VkImageType,
        pub tiling: VkImageTiling,
        pub usage: VkImageUsageFlags,
        pub flags: VkImageCreateFlags,
    }

    /// A handle type to ask about, chained to [`VkPhysicalDeviceImageFormatInfo2`].
    #[abi(c = "VkPhysicalDeviceExternalImageFormatInfo")]
    #[repr(C)]
    pub struct VkPhysicalDeviceExternalImageFormatInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub handleType: VkExternalMemoryHandleTypeFlags,
    }

    /// A format modifier to ask about, chained to [`VkPhysicalDeviceImageFormatInfo2`].
    #[abi(c = "VkPhysicalDeviceImageDrmFormatModifierInfoEXT")]
    #[repr(C)]
    pub struct VkPhysicalDeviceImageDrmFormatModifierInfoEXT {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub drmFormatModifier: u64,
        pub sharingMode: VkSharingMode,
        pub queueFamilyIndexCount: u32,
        pub pQueueFamilyIndices: *const u32,
    }

    /// The limits of an image.
    #[abi(c = "VkImageFormatProperties")]
    #[repr(C)]
    pub struct VkImageFormatProperties {
        /// Max image dimensions for this resource type.
        pub maxExtent: VkExtent3D,
        /// Max number of mipmap levels for this resource type.
        pub maxMipLevels: u32,
        /// Max array size for this resource type.
        pub maxArrayLayers: u32,
        /// Supported sample counts for this resource type.
        pub sampleCounts: VkSampleCountFlags,
        /// Max size (in bytes) of this resource type.
        pub maxResourceSize: VkDeviceSize,
    }

    /// [`VkImageFormatProperties`], with a chain of further answers.
    #[abi(c = "VkImageFormatProperties2")]
    #[repr(C)]
    pub struct VkImageFormatProperties2 {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub imageFormatProperties: VkImageFormatProperties,
    }

    /// [`VkExternalMemoryProperties`] for an image, chained to [`VkImageFormatProperties2`].
    #[abi(c = "VkExternalImageFormatProperties")]
    #[repr(C)]
    pub struct VkExternalImageFormatProperties {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub externalMemoryProperties: VkExternalMemoryProperties,
    }

    /// Layers of one level of an image.
    #[abi(c = "VkImageSubresourceLayers")]
    #[repr(C)]
    pub struct VkImageSubresourceLayers {
        pub aspectMask: VkImageAspectFlags,
        pub mipLevel: u32,
        pub baseArrayLayer: u32,
        pub layerCount: u32,
    }

    /// One region copied between a buffer and an image.
    #[abi(c = "VkBufferImageCopy")]
    #[repr(C)]
    pub struct VkBufferImageCopy {
        pub bufferOffset: VkDeviceSize,
        /// Specified in texels.
        pub bufferRowLength: u32,
        /// Specified in texels.
        pub bufferImageHeight: u32,
        pub imageSubresource: VkImageSubresourceLayers,
        /// Specified in texels.
        pub imageOffset: VkOffset3D,
        /// Specified in texels.
        pub imageExtent: VkExtent3D,
    }
}

/// A two-dimensional image (`VK_IMAGE_TYPE_2D`).
pub const VK_IMAGE_TYPE_2D: VkImageType = VkImageType(1);

impl VkImageCreateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkImageCreateInfo { field, ..VkImageCreateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::IMAGE_CREATE_INFO,
            ..Self::default()
        }
    }
}

impl VkExternalMemoryImageCreateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkExternalMemoryImageCreateInfo { field, ..VkExternalMemoryImageCreateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::EXTERNAL_MEMORY_IMAGE_CREATE_INFO,
            ..Self::default()
        }
    }
}

impl VkImageDrmFormatModifierListCreateInfoEXT {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkImageDrmFormatModifierListCreateInfoEXT { field, ..VkImageDrmFormatModifierListCreateInfoEXT::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::IMAGE_DRM_FORMAT_MODIFIER_LIST_CREATE_INFO_EXT,
            ..Self::default()
        }
    }
}

impl VkImageDrmFormatModifierPropertiesEXT {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkImageDrmFormatModifierPropertiesEXT { field, ..VkImageDrmFormatModifierPropertiesEXT::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::IMAGE_DRM_FORMAT_MODIFIER_PROPERTIES_EXT,
            ..Self::default()
        }
    }
}

impl VkMemoryDedicatedAllocateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkMemoryDedicatedAllocateInfo { field, ..VkMemoryDedicatedAllocateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::MEMORY_DEDICATED_ALLOCATE_INFO,
            ..Self::default()
        }
    }
}

impl VkImageMemoryRequirementsInfo2 {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkImageMemoryRequirementsInfo2 { field, ..VkImageMemoryRequirementsInfo2::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::IMAGE_MEMORY_REQUIREMENTS_INFO_2,
            ..Self::default()
        }
    }
}

impl VkBindImageMemoryInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkBindImageMemoryInfo { field, ..VkBindImageMemoryInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::BIND_IMAGE_MEMORY_INFO,
            ..Self::default()
        }
    }
}

impl VkPhysicalDeviceImageFormatInfo2 {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkPhysicalDeviceImageFormatInfo2 { field, ..VkPhysicalDeviceImageFormatInfo2::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::PHYSICAL_DEVICE_IMAGE_FORMAT_INFO_2,
            ..Self::default()
        }
    }
}

impl VkPhysicalDeviceExternalImageFormatInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkPhysicalDeviceExternalImageFormatInfo { field, ..VkPhysicalDeviceExternalImageFormatInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::PHYSICAL_DEVICE_EXTERNAL_IMAGE_FORMAT_INFO,
            ..Self::default()
        }
    }
}

impl VkPhysicalDeviceImageDrmFormatModifierInfoEXT {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkPhysicalDeviceImageDrmFormatModifierInfoEXT { field, ..VkPhysicalDeviceImageDrmFormatModifierInfoEXT::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::PHYSICAL_DEVICE_IMAGE_DRM_FORMAT_MODIFIER_INFO_EXT,
            ..Self::default()
        }
    }
}

impl VkImageFormatProperties2 {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkImageFormatProperties2 { field, ..VkImageFormatProperties2::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::IMAGE_FORMAT_PROPERTIES_2,
            ..Self::default()
        }
    }
}

impl VkExternalImageFormatProperties {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkExternalImageFormatProperties { field, ..VkExternalImageFormatProperties::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::EXTERNAL_IMAGE_FORMAT_PROPERTIES,
            ..Self::default()
        }
    }
}
