// Copyright 2015-2026 The Khronos Group Inc.
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Command pools and command buffers: transcribed from `vk.xml` 1.4.341.

#![expect(
    missing_docs,
    reason = "each field and constant keeps the specification's name, and its meaning is the specification's"
)]

use core::ffi::{c_int, c_void};

use super::*; // the C types of the other groups, by their C names

devlib::abi! {
    /// How a command pool is made.
    #[abi(c = "VkCommandPoolCreateFlags", flags, prefix = "VK_COMMAND_POOL_CREATE_")]
    #[repr(transparent)]
    pub struct VkCommandPoolCreateFlags(pub u32);

    impl VkCommandPoolCreateFlags {
        pub const TRANSIENT_BIT: Self = Self(1);
        pub const RESET_COMMAND_BUFFER_BIT: Self = Self(2);
        pub const PROTECTED_BIT: Self = Self(4);
    }

    /// Whether a command buffer is primary or secondary.
    #[abi(c = "VkCommandBufferLevel", prefix = "VK_COMMAND_BUFFER_LEVEL_")]
    #[repr(transparent)]
    pub struct VkCommandBufferLevel(pub c_int);

    impl VkCommandBufferLevel {
        pub const PRIMARY: Self = Self(0);
        pub const SECONDARY: Self = Self(1);
    }

    /// How a command buffer will be used.
    #[abi(c = "VkCommandBufferUsageFlags", flags, prefix = "VK_COMMAND_BUFFER_USAGE_")]
    #[repr(transparent)]
    pub struct VkCommandBufferUsageFlags(pub u32);

    impl VkCommandBufferUsageFlags {
        pub const ONE_TIME_SUBMIT_BIT: Self = Self(1);
        pub const RENDER_PASS_CONTINUE_BIT: Self = Self(2);
        pub const SIMULTANEOUS_USE_BIT: Self = Self(4);
    }

    /// How a query runs.
    #[abi(c = "VkQueryControlFlags", flags, prefix = "VK_QUERY_CONTROL_")]
    #[repr(transparent)]
    pub struct VkQueryControlFlags(pub u32);

    impl VkQueryControlFlags {
        pub const PRECISE_BIT: Self = Self(1);
    }

    /// Which pipeline statistics a query counts.
    #[abi(c = "VkQueryPipelineStatisticFlags", flags, prefix = "VK_QUERY_PIPELINE_STATISTIC_")]
    #[repr(transparent)]
    pub struct VkQueryPipelineStatisticFlags(pub u32);

    impl VkQueryPipelineStatisticFlags {
        pub const INPUT_ASSEMBLY_VERTICES_BIT: Self = Self(1);
        pub const INPUT_ASSEMBLY_PRIMITIVES_BIT: Self = Self(2);
        pub const VERTEX_SHADER_INVOCATIONS_BIT: Self = Self(4);
        pub const GEOMETRY_SHADER_INVOCATIONS_BIT: Self = Self(8);
        pub const GEOMETRY_SHADER_PRIMITIVES_BIT: Self = Self(16);
        pub const CLIPPING_INVOCATIONS_BIT: Self = Self(32);
        pub const CLIPPING_PRIMITIVES_BIT: Self = Self(64);
        pub const FRAGMENT_SHADER_INVOCATIONS_BIT: Self = Self(128);
        pub const TESSELLATION_CONTROL_SHADER_PATCHES_BIT: Self = Self(256);
        pub const TESSELLATION_EVALUATION_SHADER_INVOCATIONS_BIT: Self = Self(512);
        pub const COMPUTE_SHADER_INVOCATIONS_BIT: Self = Self(1024);
    }

    /// What `vkCreateCommandPool` makes.
    #[abi(c = "VkCommandPoolCreateInfo")]
    #[repr(C)]
    pub struct VkCommandPoolCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        /// Command pool creation flags.
        pub flags: VkCommandPoolCreateFlags,
        pub queueFamilyIndex: u32,
    }

    /// What `vkAllocateCommandBuffers` allocates.
    #[abi(c = "VkCommandBufferAllocateInfo")]
    #[repr(C)]
    pub struct VkCommandBufferAllocateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub commandPool: VkCommandPool,
        pub level: VkCommandBufferLevel,
        pub commandBufferCount: u32,
    }

    /// What a secondary command buffer inherits.
    #[abi(c = "VkCommandBufferInheritanceInfo")]
    #[repr(C)]
    pub struct VkCommandBufferInheritanceInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        /// Render pass for secondary command buffers.
        pub renderPass: VkRenderPass,
        pub subpass: u32,
        /// Framebuffer for secondary command buffers.
        pub framebuffer: VkFramebuffer,
        /// Whether this secondary command buffer may be executed during an occlusion query.
        pub occlusionQueryEnable: VkBool32,
        /// Query flags used by this secondary command buffer, if executed during an occlusion query.
        pub queryFlags: VkQueryControlFlags,
        /// Pipeline statistics that may be counted for this secondary command buffer.
        pub pipelineStatistics: VkQueryPipelineStatisticFlags,
    }

    /// How `vkBeginCommandBuffer` begins.
    #[abi(c = "VkCommandBufferBeginInfo")]
    #[repr(C)]
    pub struct VkCommandBufferBeginInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        /// Command buffer usage flags.
        pub flags: VkCommandBufferUsageFlags,
        /// Pointer to inheritance info for secondary command buffers.
        pub pInheritanceInfo: *const VkCommandBufferInheritanceInfo,
    }

    /// One region `vkCmdCopyBuffer` copies.
    #[abi(c = "VkBufferCopy")]
    #[repr(C)]
    pub struct VkBufferCopy {
        pub srcOffset: VkDeviceSize,
        pub dstOffset: VkDeviceSize,
        pub size: VkDeviceSize,
    }
}

impl VkCommandPoolCreateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkCommandPoolCreateInfo { field, ..VkCommandPoolCreateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::COMMAND_POOL_CREATE_INFO,
            ..Self::default()
        }
    }
}

impl VkCommandBufferAllocateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkCommandBufferAllocateInfo { field, ..VkCommandBufferAllocateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::COMMAND_BUFFER_ALLOCATE_INFO,
            ..Self::default()
        }
    }
}

impl VkCommandBufferInheritanceInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkCommandBufferInheritanceInfo { field, ..VkCommandBufferInheritanceInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::COMMAND_BUFFER_INHERITANCE_INFO,
            ..Self::default()
        }
    }
}

impl VkCommandBufferBeginInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkCommandBufferBeginInfo { field, ..VkCommandBufferBeginInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::COMMAND_BUFFER_BEGIN_INFO,
            ..Self::default()
        }
    }
}
