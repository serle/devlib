// Copyright 2015-2026 The Khronos Group Inc.
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Semaphores, fences, barriers and submission: transcribed from `vk.xml` 1.4.341.

#![expect(
    missing_docs,
    reason = "each field and constant keeps the specification's name, and its meaning is the specification's"
)]

use core::ffi::{c_int, c_void};

use super::*; // the C types of the other groups, by their C names

devlib::abi! {
    /// Whether a semaphore is binary or a timeline.
    #[abi(c = "VkSemaphoreType", prefix = "VK_SEMAPHORE_TYPE_")]
    #[repr(transparent)]
    pub struct VkSemaphoreType(pub c_int);

    impl VkSemaphoreType {
        pub const BINARY: Self = Self(0);
        pub const TIMELINE: Self = Self(1);
    }

    /// Reserved: zero.
    #[abi(c = "VkSemaphoreCreateFlags", flags, prefix = "VK_SEMAPHORE_CREATE_")]
    #[repr(transparent)]
    pub struct VkSemaphoreCreateFlags(pub u32);

    /// How a semaphore import holds: temporarily, or for good.
    #[abi(c = "VkSemaphoreImportFlags", flags, prefix = "VK_SEMAPHORE_IMPORT_")]
    #[repr(transparent)]
    pub struct VkSemaphoreImportFlags(pub u32);

    impl VkSemaphoreImportFlags {
        pub const TEMPORARY_BIT: Self = Self(1);
    }

    /// Whether a wait waits for every semaphore or any.
    #[abi(c = "VkSemaphoreWaitFlags", flags, prefix = "VK_SEMAPHORE_WAIT_")]
    #[repr(transparent)]
    pub struct VkSemaphoreWaitFlags(pub u32);

    impl VkSemaphoreWaitFlags {
        pub const ANY_BIT: Self = Self(1);
    }

    /// The kinds of handle a semaphore leaves or arrives as.
    #[abi(c = "VkExternalSemaphoreHandleTypeFlags", flags, prefix = "VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_")]
    #[repr(transparent)]
    pub struct VkExternalSemaphoreHandleTypeFlags(pub u32);

    impl VkExternalSemaphoreHandleTypeFlags {
        pub const OPAQUE_FD_BIT: Self = Self(1);
        pub const OPAQUE_WIN32_BIT: Self = Self(2);
        pub const OPAQUE_WIN32_KMT_BIT: Self = Self(4);
        pub const D3D12_FENCE_BIT: Self = Self(8);
        pub const SYNC_FD_BIT: Self = Self(16);
    }

    /// What a kind of handle can do for a semaphore.
    #[abi(c = "VkExternalSemaphoreFeatureFlags", flags, prefix = "VK_EXTERNAL_SEMAPHORE_FEATURE_")]
    #[repr(transparent)]
    pub struct VkExternalSemaphoreFeatureFlags(pub u32);

    impl VkExternalSemaphoreFeatureFlags {
        pub const EXPORTABLE_BIT: Self = Self(1);
        pub const IMPORTABLE_BIT: Self = Self(2);
    }

    /// How a fence is made.
    #[abi(c = "VkFenceCreateFlags", flags, prefix = "VK_FENCE_CREATE_")]
    #[repr(transparent)]
    pub struct VkFenceCreateFlags(pub u32);

    impl VkFenceCreateFlags {
        pub const SIGNALED_BIT: Self = Self(1);
    }

    /// The kinds of handle a fence leaves or arrives as.
    #[abi(c = "VkExternalFenceHandleTypeFlags", flags, prefix = "VK_EXTERNAL_FENCE_HANDLE_TYPE_")]
    #[repr(transparent)]
    pub struct VkExternalFenceHandleTypeFlags(pub u32);

    impl VkExternalFenceHandleTypeFlags {
        pub const OPAQUE_FD_BIT: Self = Self(1);
        pub const OPAQUE_WIN32_BIT: Self = Self(2);
        pub const OPAQUE_WIN32_KMT_BIT: Self = Self(4);
        pub const SYNC_FD_BIT: Self = Self(8);
    }

    /// Stages of the pipeline, as synchronization2 names them.
    #[abi(c = "VkPipelineStageFlags2", flags, prefix = "VK_PIPELINE_STAGE_2_")]
    #[repr(transparent)]
    pub struct VkPipelineStageFlags2(pub u64);

    impl VkPipelineStageFlags2 {
        pub const NONE: Self = Self(0);
        pub const TOP_OF_PIPE_BIT: Self = Self(1);
        pub const DRAW_INDIRECT_BIT: Self = Self(2);
        pub const VERTEX_INPUT_BIT: Self = Self(4);
        pub const VERTEX_SHADER_BIT: Self = Self(8);
        pub const TESSELLATION_CONTROL_SHADER_BIT: Self = Self(16);
        pub const TESSELLATION_EVALUATION_SHADER_BIT: Self = Self(32);
        pub const GEOMETRY_SHADER_BIT: Self = Self(64);
        pub const FRAGMENT_SHADER_BIT: Self = Self(128);
        pub const EARLY_FRAGMENT_TESTS_BIT: Self = Self(256);
        pub const LATE_FRAGMENT_TESTS_BIT: Self = Self(512);
        pub const COLOR_ATTACHMENT_OUTPUT_BIT: Self = Self(1024);
        pub const COMPUTE_SHADER_BIT: Self = Self(2048);
        pub const ALL_TRANSFER_BIT: Self = Self(4096);
        pub const BOTTOM_OF_PIPE_BIT: Self = Self(8192);
        pub const HOST_BIT: Self = Self(16384);
        pub const ALL_GRAPHICS_BIT: Self = Self(32768);
        pub const ALL_COMMANDS_BIT: Self = Self(65536);
        pub const COPY_BIT: Self = Self(4294967296);
        pub const RESOLVE_BIT: Self = Self(8589934592);
        pub const BLIT_BIT: Self = Self(17179869184);
        pub const CLEAR_BIT: Self = Self(34359738368);
        pub const INDEX_INPUT_BIT: Self = Self(68719476736);
        pub const VERTEX_ATTRIBUTE_INPUT_BIT: Self = Self(137438953472);
        pub const PRE_RASTERIZATION_SHADERS_BIT: Self = Self(274877906944);
    }

    /// Kinds of memory access, as synchronization2 names them.
    #[abi(c = "VkAccessFlags2", flags, prefix = "VK_ACCESS_2_")]
    #[repr(transparent)]
    pub struct VkAccessFlags2(pub u64);

    impl VkAccessFlags2 {
        pub const NONE: Self = Self(0);
        pub const INDIRECT_COMMAND_READ_BIT: Self = Self(1);
        pub const INDEX_READ_BIT: Self = Self(2);
        pub const VERTEX_ATTRIBUTE_READ_BIT: Self = Self(4);
        pub const UNIFORM_READ_BIT: Self = Self(8);
        pub const INPUT_ATTACHMENT_READ_BIT: Self = Self(16);
        pub const SHADER_READ_BIT: Self = Self(32);
        pub const SHADER_WRITE_BIT: Self = Self(64);
        pub const COLOR_ATTACHMENT_READ_BIT: Self = Self(128);
        pub const COLOR_ATTACHMENT_WRITE_BIT: Self = Self(256);
        pub const DEPTH_STENCIL_ATTACHMENT_READ_BIT: Self = Self(512);
        pub const DEPTH_STENCIL_ATTACHMENT_WRITE_BIT: Self = Self(1024);
        pub const TRANSFER_READ_BIT: Self = Self(2048);
        pub const TRANSFER_WRITE_BIT: Self = Self(4096);
        pub const HOST_READ_BIT: Self = Self(8192);
        pub const HOST_WRITE_BIT: Self = Self(16384);
        pub const MEMORY_READ_BIT: Self = Self(32768);
        pub const MEMORY_WRITE_BIT: Self = Self(65536);
        pub const SHADER_SAMPLED_READ_BIT: Self = Self(4294967296);
        pub const SHADER_STORAGE_READ_BIT: Self = Self(8589934592);
        pub const SHADER_STORAGE_WRITE_BIT: Self = Self(17179869184);
    }

    /// How a dependency is formed.
    #[abi(c = "VkDependencyFlags", flags, prefix = "VK_DEPENDENCY_")]
    #[repr(transparent)]
    pub struct VkDependencyFlags(pub u32);

    impl VkDependencyFlags {
        pub const BY_REGION_BIT: Self = Self(1);
        pub const VIEW_LOCAL_BIT: Self = Self(2);
        pub const DEVICE_GROUP_BIT: Self = Self(4);
    }

    /// How a submission is made.
    #[abi(c = "VkSubmitFlags", flags, prefix = "VK_SUBMIT_")]
    #[repr(transparent)]
    pub struct VkSubmitFlags(pub u32);

    impl VkSubmitFlags {
        pub const PROTECTED_BIT: Self = Self(1);
    }

    /// Which aspects of an image.
    #[abi(c = "VkImageAspectFlags", flags, prefix = "VK_IMAGE_ASPECT_")]
    #[repr(transparent)]
    pub struct VkImageAspectFlags(pub u32);

    impl VkImageAspectFlags {
        pub const NONE: Self = Self(0);
        pub const COLOR_BIT: Self = Self(1);
        pub const DEPTH_BIT: Self = Self(2);
        pub const STENCIL_BIT: Self = Self(4);
        pub const METADATA_BIT: Self = Self(8);
        pub const PLANE_0_BIT: Self = Self(16);
        pub const PLANE_1_BIT: Self = Self(32);
        pub const PLANE_2_BIT: Self = Self(64);
        pub const MEMORY_PLANE_0_BIT_EXT: Self = Self(128);
        pub const MEMORY_PLANE_1_BIT_EXT: Self = Self(256);
        pub const MEMORY_PLANE_2_BIT_EXT: Self = Self(512);
        pub const MEMORY_PLANE_3_BIT_EXT: Self = Self(1024);
    }

    /// How an image is laid out in memory.
    #[abi(c = "VkImageLayout", prefix = "VK_IMAGE_LAYOUT_")]
    #[repr(transparent)]
    pub struct VkImageLayout(pub c_int);

    impl VkImageLayout {
        pub const UNDEFINED: Self = Self(0);
        pub const GENERAL: Self = Self(1);
        pub const COLOR_ATTACHMENT_OPTIMAL: Self = Self(2);
        pub const SHADER_READ_ONLY_OPTIMAL: Self = Self(5);
        pub const TRANSFER_SRC_OPTIMAL: Self = Self(6);
        pub const TRANSFER_DST_OPTIMAL: Self = Self(7);
    }

    /// What `vkCreateSemaphore` makes.
    #[abi(c = "VkSemaphoreCreateInfo")]
    #[repr(C)]
    pub struct VkSemaphoreCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        /// Semaphore creation flags.
        pub flags: VkSemaphoreCreateFlags,
    }

    /// The handle types a semaphore may be exported as.
    #[abi(c = "VkExportSemaphoreCreateInfo")]
    #[repr(C)]
    pub struct VkExportSemaphoreCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub handleTypes: VkExternalSemaphoreHandleTypeFlags,
    }

    /// A semaphore's type and, for a timeline, its first value.
    #[abi(c = "VkSemaphoreTypeCreateInfo")]
    #[repr(C)]
    pub struct VkSemaphoreTypeCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub semaphoreType: VkSemaphoreType,
        pub initialValue: u64,
    }

    /// Which semaphore `vkGetSemaphoreFdKHR` exports, and as what.
    #[abi(c = "VkSemaphoreGetFdInfoKHR")]
    #[repr(C)]
    pub struct VkSemaphoreGetFdInfoKHR {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub semaphore: VkSemaphore,
        pub handleType: VkExternalSemaphoreHandleTypeFlags,
    }

    /// A descriptor a semaphore imports.
    #[abi(c = "VkImportSemaphoreFdInfoKHR")]
    #[repr(C)]
    pub struct VkImportSemaphoreFdInfoKHR {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub semaphore: VkSemaphore,
        pub flags: VkSemaphoreImportFlags,
        pub handleType: VkExternalSemaphoreHandleTypeFlags,
        pub fd: c_int,
    }

    /// A timeline and the value the host signals it to.
    #[abi(c = "VkSemaphoreSignalInfo")]
    #[repr(C)]
    pub struct VkSemaphoreSignalInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub semaphore: VkSemaphore,
        pub value: u64,
    }

    /// Timelines and the values a wait waits for.
    #[abi(c = "VkSemaphoreWaitInfo")]
    #[repr(C)]
    pub struct VkSemaphoreWaitInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkSemaphoreWaitFlags,
        pub semaphoreCount: u32,
        pub pSemaphores: *const VkSemaphore,
        pub pValues: *const u64,
    }

    /// A handle type to ask a semaphore's support of.
    #[abi(c = "VkPhysicalDeviceExternalSemaphoreInfo")]
    #[repr(C)]
    pub struct VkPhysicalDeviceExternalSemaphoreInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub handleType: VkExternalSemaphoreHandleTypeFlags,
    }

    /// What a handle type can do for a semaphore.
    #[abi(c = "VkExternalSemaphoreProperties")]
    #[repr(C)]
    pub struct VkExternalSemaphoreProperties {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub exportFromImportedHandleTypes: VkExternalSemaphoreHandleTypeFlags,
        pub compatibleHandleTypes: VkExternalSemaphoreHandleTypeFlags,
        pub externalSemaphoreFeatures: VkExternalSemaphoreFeatureFlags,
    }

    /// What `vkCreateFence` makes.
    #[abi(c = "VkFenceCreateInfo")]
    #[repr(C)]
    pub struct VkFenceCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        /// Fence creation flags.
        pub flags: VkFenceCreateFlags,
    }

    /// The handle types a fence may be exported as.
    #[abi(c = "VkExportFenceCreateInfo")]
    #[repr(C)]
    pub struct VkExportFenceCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub handleTypes: VkExternalFenceHandleTypeFlags,
    }

    /// Which fence `vkGetFenceFdKHR` exports, and as what.
    #[abi(c = "VkFenceGetFdInfoKHR")]
    #[repr(C)]
    pub struct VkFenceGetFdInfoKHR {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub fence: VkFence,
        pub handleType: VkExternalFenceHandleTypeFlags,
    }

    /// A barrier over all memory.
    #[abi(c = "VkMemoryBarrier2")]
    #[repr(C)]
    pub struct VkMemoryBarrier2 {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub srcStageMask: VkPipelineStageFlags2,
        pub srcAccessMask: VkAccessFlags2,
        pub dstStageMask: VkPipelineStageFlags2,
        pub dstAccessMask: VkAccessFlags2,
    }

    /// A barrier over a range of a buffer, and its transfer between queue families.
    #[abi(c = "VkBufferMemoryBarrier2")]
    #[repr(C)]
    pub struct VkBufferMemoryBarrier2 {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub srcStageMask: VkPipelineStageFlags2,
        pub srcAccessMask: VkAccessFlags2,
        pub dstStageMask: VkPipelineStageFlags2,
        pub dstAccessMask: VkAccessFlags2,
        pub srcQueueFamilyIndex: u32,
        pub dstQueueFamilyIndex: u32,
        pub buffer: VkBuffer,
        pub offset: VkDeviceSize,
        pub size: VkDeviceSize,
    }

    /// Which part of an image.
    #[abi(c = "VkImageSubresourceRange")]
    #[repr(C)]
    pub struct VkImageSubresourceRange {
        pub aspectMask: VkImageAspectFlags,
        pub baseMipLevel: u32,
        pub levelCount: u32,
        pub baseArrayLayer: u32,
        pub layerCount: u32,
    }

    /// A barrier over part of an image.
    #[abi(c = "VkImageMemoryBarrier2")]
    #[repr(C)]
    pub struct VkImageMemoryBarrier2 {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub srcStageMask: VkPipelineStageFlags2,
        pub srcAccessMask: VkAccessFlags2,
        pub dstStageMask: VkPipelineStageFlags2,
        pub dstAccessMask: VkAccessFlags2,
        pub oldLayout: VkImageLayout,
        pub newLayout: VkImageLayout,
        pub srcQueueFamilyIndex: u32,
        pub dstQueueFamilyIndex: u32,
        pub image: VkImage,
        pub subresourceRange: VkImageSubresourceRange,
    }

    /// The barriers `vkCmdPipelineBarrier2` records.
    #[abi(c = "VkDependencyInfo")]
    #[repr(C)]
    pub struct VkDependencyInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub dependencyFlags: VkDependencyFlags,
        pub memoryBarrierCount: u32,
        pub pMemoryBarriers: *const VkMemoryBarrier2,
        pub bufferMemoryBarrierCount: u32,
        pub pBufferMemoryBarriers: *const VkBufferMemoryBarrier2,
        pub imageMemoryBarrierCount: u32,
        pub pImageMemoryBarriers: *const VkImageMemoryBarrier2,
    }

    /// A semaphore a submission waits on or signals, at a value and stage.
    #[abi(c = "VkSemaphoreSubmitInfo")]
    #[repr(C)]
    pub struct VkSemaphoreSubmitInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub semaphore: VkSemaphore,
        pub value: u64,
        pub stageMask: VkPipelineStageFlags2,
        pub deviceIndex: u32,
    }

    /// A command buffer a submission runs.
    #[abi(c = "VkCommandBufferSubmitInfo")]
    #[repr(C)]
    pub struct VkCommandBufferSubmitInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub commandBuffer: VkCommandBuffer,
        pub deviceMask: u32,
    }

    /// One submission of `vkQueueSubmit2`.
    #[abi(c = "VkSubmitInfo2")]
    #[repr(C)]
    pub struct VkSubmitInfo2 {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkSubmitFlags,
        pub waitSemaphoreInfoCount: u32,
        pub pWaitSemaphoreInfos: *const VkSemaphoreSubmitInfo,
        pub commandBufferInfoCount: u32,
        pub pCommandBufferInfos: *const VkCommandBufferSubmitInfo,
        pub signalSemaphoreInfoCount: u32,
        pub pSignalSemaphoreInfos: *const VkSemaphoreSubmitInfo,
    }
}

impl VkSemaphoreCreateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkSemaphoreCreateInfo { field, ..VkSemaphoreCreateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::SEMAPHORE_CREATE_INFO,
            ..Self::default()
        }
    }
}

impl VkExportSemaphoreCreateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkExportSemaphoreCreateInfo { field, ..VkExportSemaphoreCreateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::EXPORT_SEMAPHORE_CREATE_INFO,
            ..Self::default()
        }
    }
}

impl VkSemaphoreTypeCreateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkSemaphoreTypeCreateInfo { field, ..VkSemaphoreTypeCreateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::SEMAPHORE_TYPE_CREATE_INFO,
            ..Self::default()
        }
    }
}

impl VkSemaphoreGetFdInfoKHR {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkSemaphoreGetFdInfoKHR { field, ..VkSemaphoreGetFdInfoKHR::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::SEMAPHORE_GET_FD_INFO_KHR,
            ..Self::default()
        }
    }
}

impl VkImportSemaphoreFdInfoKHR {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkImportSemaphoreFdInfoKHR { field, ..VkImportSemaphoreFdInfoKHR::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::IMPORT_SEMAPHORE_FD_INFO_KHR,
            ..Self::default()
        }
    }
}

impl VkSemaphoreSignalInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkSemaphoreSignalInfo { field, ..VkSemaphoreSignalInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::SEMAPHORE_SIGNAL_INFO,
            ..Self::default()
        }
    }
}

impl VkSemaphoreWaitInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkSemaphoreWaitInfo { field, ..VkSemaphoreWaitInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::SEMAPHORE_WAIT_INFO,
            ..Self::default()
        }
    }
}

impl VkPhysicalDeviceExternalSemaphoreInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkPhysicalDeviceExternalSemaphoreInfo { field, ..VkPhysicalDeviceExternalSemaphoreInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::PHYSICAL_DEVICE_EXTERNAL_SEMAPHORE_INFO,
            ..Self::default()
        }
    }
}

impl VkExternalSemaphoreProperties {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkExternalSemaphoreProperties { field, ..VkExternalSemaphoreProperties::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::EXTERNAL_SEMAPHORE_PROPERTIES,
            ..Self::default()
        }
    }
}

impl VkFenceCreateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkFenceCreateInfo { field, ..VkFenceCreateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::FENCE_CREATE_INFO,
            ..Self::default()
        }
    }
}

impl VkExportFenceCreateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkExportFenceCreateInfo { field, ..VkExportFenceCreateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::EXPORT_FENCE_CREATE_INFO,
            ..Self::default()
        }
    }
}

impl VkFenceGetFdInfoKHR {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkFenceGetFdInfoKHR { field, ..VkFenceGetFdInfoKHR::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::FENCE_GET_FD_INFO_KHR,
            ..Self::default()
        }
    }
}

impl VkMemoryBarrier2 {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkMemoryBarrier2 { field, ..VkMemoryBarrier2::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::MEMORY_BARRIER_2,
            ..Self::default()
        }
    }
}

impl VkBufferMemoryBarrier2 {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkBufferMemoryBarrier2 { field, ..VkBufferMemoryBarrier2::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::BUFFER_MEMORY_BARRIER_2,
            ..Self::default()
        }
    }
}

impl VkImageMemoryBarrier2 {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkImageMemoryBarrier2 { field, ..VkImageMemoryBarrier2::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::IMAGE_MEMORY_BARRIER_2,
            ..Self::default()
        }
    }
}

impl VkDependencyInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkDependencyInfo { field, ..VkDependencyInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::DEPENDENCY_INFO,
            ..Self::default()
        }
    }
}

impl VkSemaphoreSubmitInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkSemaphoreSubmitInfo { field, ..VkSemaphoreSubmitInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::SEMAPHORE_SUBMIT_INFO,
            ..Self::default()
        }
    }
}

impl VkCommandBufferSubmitInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkCommandBufferSubmitInfo { field, ..VkCommandBufferSubmitInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::COMMAND_BUFFER_SUBMIT_INFO,
            ..Self::default()
        }
    }
}

impl VkSubmitInfo2 {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkSubmitInfo2 { field, ..VkSubmitInfo2::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::SUBMIT_INFO_2,
            ..Self::default()
        }
    }
}
