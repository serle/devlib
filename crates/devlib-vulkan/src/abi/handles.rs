// Copyright 2015-2026 The Khronos Group Inc.
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! What the library hands out: a pointer to an opaque type of its own per kind of object, so
//! that a `VkDeviceMemory` is never passed where a `VkBuffer` goes. On x86-64 every handle is a
//! pointer, the non-dispatchable ones too (`VK_USE_64_BIT_PTR_DEFINES`). Transcribed from
//! `vk.xml` 1.4.341.

/// Writes each handle's opaque type and its pointer alias.
macro_rules! handles {
    ($($handle:ident, $opaque:ident, $c:literal, $doc:literal;)* { $($rest:tt)* }) => {
        devlib::abi! {
            $(
                #[doc = concat!("What [`", stringify!($handle), "`] points to.")]
                #[abi(c = $c, opaque)]
                pub struct $opaque;
            )*
            $($rest)*
        }

        $(
            #[doc = $doc]
            pub type $handle = *mut $opaque;
        )*
    };
}

handles! {
    VkInstance, VkInstance_T, "struct VkInstance_T", "An instance: the program's connection to the loader and its drivers.";
    VkPhysicalDevice, VkPhysicalDevice_T, "struct VkPhysicalDevice_T", "A physical device, as the instance lists it.";
    VkDevice, VkDevice_T, "struct VkDevice_T", "A logical device made from a physical one.";
    VkQueue, VkQueue_T, "struct VkQueue_T", "A queue of a device.";
    VkCommandBuffer, VkCommandBuffer_T, "struct VkCommandBuffer_T", "A command buffer.";
    VkDeviceMemory, VkDeviceMemory_T, "struct VkDeviceMemory_T", "An allocation of device memory.";
    VkBuffer, VkBuffer_T, "struct VkBuffer_T", "A buffer.";
    VkImage, VkImage_T, "struct VkImage_T", "An image.";
    VkSemaphore, VkSemaphore_T, "struct VkSemaphore_T", "A semaphore, binary or a timeline.";
    VkFence, VkFence_T, "struct VkFence_T", "A fence.";
    VkCommandPool, VkCommandPool_T, "struct VkCommandPool_T", "A pool command buffers are allocated from.";
    VkRenderPass, VkRenderPass_T, "struct VkRenderPass_T", "A render pass.";
    VkFramebuffer, VkFramebuffer_T, "struct VkFramebuffer_T", "A framebuffer.";
    {
    /// The constants of the API this crate repeats.
    #[abi(c = "uint32_t", prefix = "VK_")]
    #[repr(transparent)]
    pub struct ApiConstants(pub u32);

    impl ApiConstants {
        /// The bytes of a UUID.
        pub const UUID_SIZE: Self = Self(16);
        /// No queue family: the near side of a barrier over a concurrent buffer.
        pub const QUEUE_FAMILY_IGNORED: Self = Self(!0);
        /// Another API, or another device object of this physical device.
        pub const QUEUE_FAMILY_EXTERNAL: Self = Self(!1);
        /// Any other device: a card, or another driver's device (`VK_EXT_queue_family_foreign`).
        #[abi(c = "VK_QUEUE_FAMILY_FOREIGN_EXT")]
        pub const QUEUE_FAMILY_FOREIGN: Self = Self(!2);
        /// The header's version.
        pub const HEADER_VERSION: Self = Self(341);
    }
    }
}

/// A size or offset in device memory.
pub type VkDeviceSize = u64;
/// A boolean as C passes it: 0 or 1.
pub type VkBool32 = u32;

/// The allocator a call may be given. devlib never builds one: every row is called with none,
/// so the type has no fields to write.
#[derive(Debug)]
pub struct VkAllocationCallbacks {
    _opaque: [u8; 0],
}

/// The rest of the range: a size that runs to the end of a buffer or allocation.
pub const VK_WHOLE_SIZE: u64 = !0;
