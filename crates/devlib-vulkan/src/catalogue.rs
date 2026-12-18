// Copyright 2015-2026 The Khronos Group Inc.
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The library's entries, one per C command: what a stage that stages memory on a GPU, shares
//! it with another API or device, or records and submits work calls.
//!
//! Global and instance commands resolve by name: the loader exports each as a trampoline that
//! dispatches on its first handle. Device commands are a group of slots read through
//! `vkGetDeviceProcAddr` for one device: the driver's own function, or null for an extension
//! the device was not made with. Every signature and code is transcribed from `vk.xml`
//! 1.4.341.

#![expect(
    non_snake_case,
    reason = "each method and argument keeps its C name, so the specification reads across"
)]

use core::ffi::{c_char, c_int, c_void};

use crate::abi;
use crate::library::Vulkan;

devlib::catalogue! {
    // SAFETY: every signature and C type is transcribed from vk.xml 1.4.341 and compared with
    // vulkan_core.h 1.4.341 by `tests/prototypes.rs` and `tests/abi.rs`; every code is vk.xml's
    // `errorcodes` for the row, or seen on the A1000 where the row says `observed`.
    unsafe library: Vulkan,
    file: "libvulkan.so.1",
    codes: crate::codes,
    code_lists: {
        // Out of memory, on either side.
        MEMORY: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
        // Sticky: once a device is lost, every later wait, idle and submit of it answers this.
        LOST: [ERROR_DEVICE_LOST],
        // What a wrong call is answered; the second only under a validation layer.
        MISUSE: [ERROR_UNKNOWN, ERROR_VALIDATION_FAILED],
    },
    functions: {
        // The loader and the instance.
        /// The instance extensions the loader offers, or a layer's: `INCOMPLETE` when the array
        /// had room for fewer than there are.
        vkEnumerateInstanceExtensionProperties: {
            signature: unsafe extern "C" fn(
                pLayerName: *const c_char, pPropertyCount: *mut u32,
                pProperties: *mut abi::VkExtensionProperties,
            ) -> abi::VkResult,
            fails: { code: negative },
            environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY, ERROR_LAYER_NOT_PRESENT],
            misuse: MISUSE, on: none, moves_ownership: false, refused_writes: nothing,
        },
        /// Makes an instance. Destroyed once, with `vkDestroyInstance`.
        vkCreateInstance: {
            signature: unsafe extern "C" fn(
                pCreateInfo: *const abi::VkInstanceCreateInfo,
                pAllocator: *const abi::VkAllocationCallbacks, pInstance: *mut abi::VkInstance,
            ) -> abi::VkResult,
            fails: { code: negative },
            environmental: [
                ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY, ERROR_INITIALIZATION_FAILED,
                ERROR_LAYER_NOT_PRESENT, ERROR_EXTENSION_NOT_PRESENT, ERROR_INCOMPATIBLE_DRIVER,
            ],
            misuse: MISUSE, on: none, moves_ownership: true, refused_writes: nothing,
        },
        /// Destroys an instance, after every device made from it.
        vkDestroyInstance: {
            signature: unsafe extern "C" fn(
                instance: abi::VkInstance, pAllocator: *const abi::VkAllocationCallbacks,
            ),
            fails: never, on: instance, moves_ownership: true, undoes: true,
        },
        /// The instance's physical devices, in the loader's order: `INCOMPLETE` when the array
        /// had room for fewer than there are.
        vkEnumeratePhysicalDevices: {
            signature: unsafe extern "C" fn(
                instance: abi::VkInstance, pPhysicalDeviceCount: *mut u32,
                pPhysicalDevices: *mut abi::VkPhysicalDevice,
            ) -> abi::VkResult,
            fails: { code: negative },
            environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY, ERROR_INITIALIZATION_FAILED],
            misuse: MISUSE, on: instance, moves_ownership: false, refused_writes: nothing,
        },

        // A physical device: every void row answers into its out structure.
        /// A physical device's properties, and those of the structures chained to them.
        vkGetPhysicalDeviceProperties2: {
            signature: unsafe extern "C" fn(
                physicalDevice: abi::VkPhysicalDevice,
                pProperties: *mut abi::VkPhysicalDeviceProperties2,
            ),
            fails: never, on: physicalDevice, moves_ownership: false,
        },
        /// A physical device's memory types and heaps.
        vkGetPhysicalDeviceMemoryProperties2: {
            signature: unsafe extern "C" fn(
                physicalDevice: abi::VkPhysicalDevice,
                pMemoryProperties: *mut abi::VkPhysicalDeviceMemoryProperties2,
            ),
            fails: never, on: physicalDevice, moves_ownership: false,
        },
        /// A physical device's queue families.
        vkGetPhysicalDeviceQueueFamilyProperties2: {
            signature: unsafe extern "C" fn(
                physicalDevice: abi::VkPhysicalDevice, pQueueFamilyPropertyCount: *mut u32,
                pQueueFamilyProperties: *mut abi::VkQueueFamilyProperties2,
            ),
            fails: never, on: physicalDevice, moves_ownership: false,
        },
        /// A physical device's features, and those of the structures chained to them.
        vkGetPhysicalDeviceFeatures2: {
            signature: unsafe extern "C" fn(
                physicalDevice: abi::VkPhysicalDevice, pFeatures: *mut abi::VkPhysicalDeviceFeatures2,
            ),
            fails: never, on: physicalDevice, moves_ownership: false,
        },
        /// The device extensions a physical device offers: `INCOMPLETE` when the array had
        /// room for fewer than there are.
        vkEnumerateDeviceExtensionProperties: {
            signature: unsafe extern "C" fn(
                physicalDevice: abi::VkPhysicalDevice, pLayerName: *const c_char,
                pPropertyCount: *mut u32, pProperties: *mut abi::VkExtensionProperties,
            ) -> abi::VkResult,
            fails: { code: negative },
            environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY, ERROR_LAYER_NOT_PRESENT],
            misuse: MISUSE, on: physicalDevice, moves_ownership: false, refused_writes: nothing,
        },
        /// Whether a buffer of a use can be exported or imported as a handle type.
        vkGetPhysicalDeviceExternalBufferProperties: {
            signature: unsafe extern "C" fn(
                physicalDevice: abi::VkPhysicalDevice,
                pExternalBufferInfo: *const abi::VkPhysicalDeviceExternalBufferInfo,
                pExternalBufferProperties: *mut abi::VkExternalBufferProperties,
            ),
            fails: never, on: physicalDevice, moves_ownership: false,
        },
        /// Whether a semaphore can be exported or imported as a handle type.
        vkGetPhysicalDeviceExternalSemaphoreProperties: {
            signature: unsafe extern "C" fn(
                physicalDevice: abi::VkPhysicalDevice,
                pExternalSemaphoreInfo: *const abi::VkPhysicalDeviceExternalSemaphoreInfo,
                pExternalSemaphoreProperties: *mut abi::VkExternalSemaphoreProperties,
            ),
            fails: never, on: physicalDevice, moves_ownership: false,
        },
        /// What a format can be used for, and through a chained list its format modifiers.
        vkGetPhysicalDeviceFormatProperties2: {
            signature: unsafe extern "C" fn(
                physicalDevice: abi::VkPhysicalDevice, format: abi::VkFormat,
                pFormatProperties: *mut abi::VkFormatProperties2,
            ),
            fails: never, on: physicalDevice, moves_ownership: false,
        },
        /// The limits of an image, and what its memory can be exported as, for a format, use and
        /// modifier: `ERROR_FORMAT_NOT_SUPPORTED` is the answer "no such image".
        vkGetPhysicalDeviceImageFormatProperties2: {
            signature: unsafe extern "C" fn(
                physicalDevice: abi::VkPhysicalDevice,
                pImageFormatInfo: *const abi::VkPhysicalDeviceImageFormatInfo2,
                pImageFormatProperties: *mut abi::VkImageFormatProperties2,
            ) -> abi::VkResult,
            fails: { code: negative },
            environmental: [
                ERROR_FORMAT_NOT_SUPPORTED, ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY,
            ],
            misuse: MISUSE, on: physicalDevice, moves_ownership: false, refused_writes: nothing,
        },
        /// Makes a device from a physical one. Destroyed once, with `vkDestroyDevice`.
        vkCreateDevice: {
            signature: unsafe extern "C" fn(
                physicalDevice: abi::VkPhysicalDevice, pCreateInfo: *const abi::VkDeviceCreateInfo,
                pAllocator: *const abi::VkAllocationCallbacks, pDevice: *mut abi::VkDevice,
            ) -> abi::VkResult,
            fails: { code: negative },
            environmental: [
                ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY, ERROR_INITIALIZATION_FAILED,
                ERROR_EXTENSION_NOT_PRESENT, ERROR_FEATURE_NOT_PRESENT, ERROR_TOO_MANY_OBJECTS,
            ],
            misuse: MISUSE, async_error: LOST, on: physicalDevice, moves_ownership: true,
            refused_writes: nothing,
        },
    },
    slots: [{
        handle: abi::VkDevice,
        getter: vkGetDeviceProcAddr,
        entries: {
            // The device itself.
            /// Destroys a device, after every object made from it, once its work is done.
            vkDestroyDevice: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pAllocator: *const abi::VkAllocationCallbacks,
                ),
                fails: never, on: device, moves_ownership: true, undoes: true,
            },
            /// Waits until every queue of the device is idle.
            vkDeviceWaitIdle: {
                signature: unsafe extern "C" fn(device: abi::VkDevice) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, async_error: LOST, on: device, moves_ownership: false, may_wait: true,
            },
            /// One of the device's queues, by family and index.
            vkGetDeviceQueue2: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pQueueInfo: *const abi::VkDeviceQueueInfo2,
                    pQueue: *mut abi::VkQueue,
                ),
                fails: never, on: device, moves_ownership: false,
            },
            /// The memory a buffer of a description would need, without making it.
            vkGetDeviceBufferMemoryRequirements: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pInfo: *const abi::VkDeviceBufferMemoryRequirements,
                    pMemoryRequirements: *mut abi::VkMemoryRequirements2,
                ),
                fails: never, on: device, moves_ownership: false,
            },

            // Memory. Its export and import need VK_KHR_external_memory_fd, the dma-buf type
            // VK_EXT_external_memory_dma_buf, the host pointer VK_EXT_external_memory_host.
            /// Allocates device memory, or imports it from a descriptor or host pages. Freed
            /// once, with `vkFreeMemory`. A failed import on the A1000 answered
            /// `ERROR_OUT_OF_DEVICE_MEMORY`.
            vkAllocateMemory: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pAllocateInfo: *const abi::VkMemoryAllocateInfo,
                    pAllocator: *const abi::VkAllocationCallbacks, pMemory: *mut abi::VkDeviceMemory,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: [
                    ERROR_INVALID_EXTERNAL_HANDLE, ERROR_INVALID_OPAQUE_CAPTURE_ADDRESS,
                    ERROR_UNKNOWN, ERROR_VALIDATION_FAILED,
                ],
                on: device, moves_ownership: true, refused_writes: nothing,
                // the descriptor is in a structure chained from `pNext`
                takes: { arg: pAllocateInfo.pNext, when: varies },
            },
            /// Frees memory, unmapping it first if it is mapped.
            vkFreeMemory: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, memory: abi::VkDeviceMemory,
                    pAllocator: *const abi::VkAllocationCallbacks,
                ),
                fails: never, on: memory, moves_ownership: true, undoes: true,
            },
            /// Maps host-visible memory into the process. Unmapped once, with `vkUnmapMemory`.
            vkMapMemory: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, memory: abi::VkDeviceMemory, offset: abi::VkDeviceSize,
                    size: abi::VkDeviceSize, flags: abi::VkMemoryMapFlags, ppData: *mut *mut c_void,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY, ERROR_MEMORY_MAP_FAILED],
                misuse: MISUSE, on: memory, moves_ownership: true, refused_writes: nothing,
            },
            /// Unmaps memory.
            vkUnmapMemory: {
                signature: unsafe extern "C" fn(device: abi::VkDevice, memory: abi::VkDeviceMemory),
                fails: never, on: memory, moves_ownership: true, undoes: true,
            },
            /// Exports memory as a descriptor: a new one each call, which keeps the allocation
            /// alive until it is closed.
            vkGetMemoryFdKHR: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pGetFdInfo: *const abi::VkMemoryGetFdInfoKHR,
                    pFd: *mut c_int,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_TOO_MANY_OBJECTS, ERROR_OUT_OF_HOST_MEMORY],
                misuse: MISUSE, on: device, moves_ownership: true, refused_writes: nothing,
            },
            /// The memory types a descriptor may be imported as. A memfd given as a dma-buf
            /// answered `SUCCESS` and no type on the A1000.
            vkGetMemoryFdPropertiesKHR: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, handleType: abi::VkExternalMemoryHandleTypeFlags,
                    fd: c_int, pMemoryFdProperties: *mut abi::VkMemoryFdPropertiesKHR,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY],
                misuse: [ERROR_INVALID_EXTERNAL_HANDLE, ERROR_UNKNOWN, ERROR_VALIDATION_FAILED],
                on: device, moves_ownership: false, refused_writes: nothing,
                takes: { arg: fd, when: never },
            },
            /// The memory types a host pointer may be imported as. A misaligned pointer
            /// answered `SUCCESS` on both drivers.
            vkGetMemoryHostPointerPropertiesEXT: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, handleType: abi::VkExternalMemoryHandleTypeFlags,
                    pHostPointer: *const c_void,
                    pMemoryHostPointerProperties: *mut abi::VkMemoryHostPointerPropertiesEXT,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY],
                misuse: [ERROR_INVALID_EXTERNAL_HANDLE, ERROR_UNKNOWN, ERROR_VALIDATION_FAILED],
                on: device, moves_ownership: false, refused_writes: nothing,
            },

            // Buffers: rows, no owner here.
            /// Makes a buffer. Destroyed once, with `vkDestroyBuffer`.
            vkCreateBuffer: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pCreateInfo: *const abi::VkBufferCreateInfo,
                    pAllocator: *const abi::VkAllocationCallbacks, pBuffer: *mut abi::VkBuffer,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: [ERROR_INVALID_OPAQUE_CAPTURE_ADDRESS, ERROR_UNKNOWN, ERROR_VALIDATION_FAILED],
                on: device, moves_ownership: true, refused_writes: nothing,
            },
            /// Destroys a buffer.
            vkDestroyBuffer: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, buffer: abi::VkBuffer,
                    pAllocator: *const abi::VkAllocationCallbacks,
                ),
                fails: never, on: buffer, moves_ownership: true, undoes: true,
            },
            /// Binds buffers to memory, once each.
            vkBindBufferMemory2: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, bindInfoCount: u32,
                    pBindInfos: *const abi::VkBindBufferMemoryInfo,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: [ERROR_INVALID_OPAQUE_CAPTURE_ADDRESS, ERROR_UNKNOWN, ERROR_VALIDATION_FAILED],
                on: device, moves_ownership: true,
            },

            // Images; the modifier's row needs VK_EXT_image_drm_format_modifier.
            /// Makes an image. Destroyed once, with `vkDestroyImage`.
            vkCreateImage: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pCreateInfo: *const abi::VkImageCreateInfo,
                    pAllocator: *const abi::VkAllocationCallbacks, pImage: *mut abi::VkImage,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [
                    ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY,
                    ERROR_COMPRESSION_EXHAUSTED_EXT,
                ],
                misuse: MISUSE, on: device, moves_ownership: true, refused_writes: nothing,
            },
            /// Destroys an image, once no work on it is pending.
            vkDestroyImage: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, image: abi::VkImage,
                    pAllocator: *const abi::VkAllocationCallbacks,
                ),
                fails: never, on: image, moves_ownership: true, undoes: true,
            },
            /// The memory an image needs.
            vkGetImageMemoryRequirements2: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pInfo: *const abi::VkImageMemoryRequirementsInfo2,
                    pMemoryRequirements: *mut abi::VkMemoryRequirements2,
                ),
                fails: never, on: device, moves_ownership: false,
            },
            /// Binds images to memory, once each.
            vkBindImageMemory2: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, bindInfoCount: u32,
                    pBindInfos: *const abi::VkBindImageMemoryInfo,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, on: device, moves_ownership: true,
            },
            /// Where a plane of an image lies in its memory, and the length of its rows.
            vkGetImageSubresourceLayout: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, image: abi::VkImage,
                    pSubresource: *const abi::VkImageSubresource,
                    pLayout: *mut abi::VkSubresourceLayout,
                ),
                fails: never, on: image, moves_ownership: false,
            },
            /// The format modifier the driver made an image with.
            vkGetImageDrmFormatModifierPropertiesEXT: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, image: abi::VkImage,
                    pProperties: *mut abi::VkImageDrmFormatModifierPropertiesEXT,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY],
                misuse: MISUSE, on: image, moves_ownership: false, refused_writes: nothing,
            },

            // Semaphores; export and import need VK_KHR_external_semaphore_fd.
            /// Makes a semaphore, binary or a timeline. Destroyed once, with
            /// `vkDestroySemaphore`. An export llvmpipe does not offer answered
            /// `ERROR_INVALID_EXTERNAL_HANDLE`.
            vkCreateSemaphore: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pCreateInfo: *const abi::VkSemaphoreCreateInfo,
                    pAllocator: *const abi::VkAllocationCallbacks, pSemaphore: *mut abi::VkSemaphore,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, on: device, moves_ownership: true, refused_writes: nothing,
            },
            /// Destroys a semaphore, once no queue operation on it is pending.
            vkDestroySemaphore: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, semaphore: abi::VkSemaphore,
                    pAllocator: *const abi::VkAllocationCallbacks,
                ),
                fails: never, on: semaphore, moves_ownership: true, undoes: true,
            },
            /// Exports a semaphore as a descriptor: an opaque one, or a sync file.
            vkGetSemaphoreFdKHR: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pGetFdInfo: *const abi::VkSemaphoreGetFdInfoKHR,
                    pFd: *mut c_int,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_TOO_MANY_OBJECTS, ERROR_OUT_OF_HOST_MEMORY],
                misuse: MISUSE, on: device, moves_ownership: true, refused_writes: nothing,
            },
            /// Imports a descriptor into a semaphore, taking it on success. On the A1000, after
            /// one failed import every later one answered `ERROR_INITIALIZATION_FAILED`.
            vkImportSemaphoreFdKHR: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pImportSemaphoreFdInfo: *const abi::VkImportSemaphoreFdInfoKHR,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY],
                observed: [ERROR_INITIALIZATION_FAILED],
                misuse: [ERROR_INVALID_EXTERNAL_HANDLE, ERROR_UNKNOWN, ERROR_VALIDATION_FAILED],
                on: device, moves_ownership: true,
                takes: { arg: pImportSemaphoreFdInfo.fd, when: varies },
            },
            /// Signals a timeline from the host. The A1000 took a value below the counter.
            vkSignalSemaphore: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pSignalInfo: *const abi::VkSemaphoreSignalInfo,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, on: device, moves_ownership: false,
            },
            /// Waits for timelines to reach values, up to `timeout` nanoseconds: `TIMEOUT` is
            /// an answer.
            vkWaitSemaphores: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pWaitInfo: *const abi::VkSemaphoreWaitInfo, timeout: u64,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, async_error: LOST, on: device, moves_ownership: false, may_wait: true,
            },
            /// A timeline's counter.
            vkGetSemaphoreCounterValue: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, semaphore: abi::VkSemaphore, pValue: *mut u64,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, async_error: LOST, on: semaphore, moves_ownership: false,
                refused_writes: nothing,
            },

            // Submission and recording: rows, no owner here.
            /// Submits work to a queue; the memory it touches is the submitter's until the work
            /// signals.
            vkQueueSubmit2: {
                signature: unsafe extern "C" fn(
                    queue: abi::VkQueue, submitCount: u32, pSubmits: *const abi::VkSubmitInfo2,
                    fence: abi::VkFence,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, async_error: LOST, on: queue, moves_ownership: true, may_wait: true,
            },
            /// Waits until a queue is idle.
            vkQueueWaitIdle: {
                signature: unsafe extern "C" fn(queue: abi::VkQueue) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, async_error: LOST, on: queue, moves_ownership: false, may_wait: true,
            },
            /// Makes a command pool. Destroyed once, with `vkDestroyCommandPool`.
            vkCreateCommandPool: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pCreateInfo: *const abi::VkCommandPoolCreateInfo,
                    pAllocator: *const abi::VkAllocationCallbacks,
                    pCommandPool: *mut abi::VkCommandPool,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, on: device, moves_ownership: true, refused_writes: nothing,
            },
            /// Destroys a command pool and every command buffer allocated from it.
            vkDestroyCommandPool: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, commandPool: abi::VkCommandPool,
                    pAllocator: *const abi::VkAllocationCallbacks,
                ),
                fails: never, on: commandPool, moves_ownership: true, undoes: true,
            },
            /// Allocates command buffers from a pool. On a failure every entry of
            /// `pCommandBuffers` is null: the specification's word, not observed.
            vkAllocateCommandBuffers: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pAllocateInfo: *const abi::VkCommandBufferAllocateInfo,
                    pCommandBuffers: *mut abi::VkCommandBuffer,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, on: device, moves_ownership: true,
                refused_writes: { pCommandBuffers: zero },
            },
            /// Frees command buffers back to their pool.
            vkFreeCommandBuffers: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, commandPool: abi::VkCommandPool, commandBufferCount: u32,
                    pCommandBuffers: *const abi::VkCommandBuffer,
                ),
                fails: never, on: commandPool, moves_ownership: true, undoes: true,
            },
            /// Starts recording a command buffer.
            vkBeginCommandBuffer: {
                signature: unsafe extern "C" fn(
                    commandBuffer: abi::VkCommandBuffer,
                    pBeginInfo: *const abi::VkCommandBufferBeginInfo,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, on: commandBuffer, moves_ownership: false,
            },
            /// Ends recording a command buffer.
            vkEndCommandBuffer: {
                signature: unsafe extern "C" fn(commandBuffer: abi::VkCommandBuffer) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: [ERROR_INVALID_VIDEO_STD_PARAMETERS_KHR, ERROR_UNKNOWN, ERROR_VALIDATION_FAILED],
                on: commandBuffer, moves_ownership: false,
            },
            /// Records barriers: among them a range's release to, or acquire from, another
            /// queue family.
            vkCmdPipelineBarrier2: {
                signature: unsafe extern "C" fn(
                    commandBuffer: abi::VkCommandBuffer, pDependencyInfo: *const abi::VkDependencyInfo,
                ),
                fails: never, on: commandBuffer, moves_ownership: false,
            },
            /// Records a fill of a buffer's range with a 32-bit word: the offset and size are
            /// multiples of 4, or the size is `VK_WHOLE_SIZE`.
            vkCmdFillBuffer: {
                signature: unsafe extern "C" fn(
                    commandBuffer: abi::VkCommandBuffer, dstBuffer: abi::VkBuffer,
                    dstOffset: abi::VkDeviceSize, size: abi::VkDeviceSize, data: u32,
                ),
                fails: never, on: commandBuffer, moves_ownership: false,
            },
            /// Records a copy of regions from one buffer to another.
            vkCmdCopyBuffer: {
                signature: unsafe extern "C" fn(
                    commandBuffer: abi::VkCommandBuffer, srcBuffer: abi::VkBuffer,
                    dstBuffer: abi::VkBuffer, regionCount: u32, pRegions: *const abi::VkBufferCopy,
                ),
                fails: never, on: commandBuffer, moves_ownership: false,
            },
            /// Records a copy of regions of a buffer into an image.
            vkCmdCopyBufferToImage: {
                signature: unsafe extern "C" fn(
                    commandBuffer: abi::VkCommandBuffer, srcBuffer: abi::VkBuffer,
                    dstImage: abi::VkImage, dstImageLayout: abi::VkImageLayout, regionCount: u32,
                    pRegions: *const abi::VkBufferImageCopy,
                ),
                fails: never, on: commandBuffer, moves_ownership: false,
            },
            /// Records a copy of regions of an image into a buffer.
            vkCmdCopyImageToBuffer: {
                signature: unsafe extern "C" fn(
                    commandBuffer: abi::VkCommandBuffer, srcImage: abi::VkImage,
                    srcImageLayout: abi::VkImageLayout, dstBuffer: abi::VkBuffer, regionCount: u32,
                    pRegions: *const abi::VkBufferImageCopy,
                ),
                fails: never, on: commandBuffer, moves_ownership: false,
            },

            // Fences; the fence's sync file needs VK_KHR_external_fence_fd.
            /// Makes a fence. Destroyed once, with `vkDestroyFence`.
            vkCreateFence: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pCreateInfo: *const abi::VkFenceCreateInfo,
                    pAllocator: *const abi::VkAllocationCallbacks, pFence: *mut abi::VkFence,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, on: device, moves_ownership: true, refused_writes: nothing,
            },
            /// Destroys a fence, once no submission that signals it is pending.
            vkDestroyFence: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, fence: abi::VkFence,
                    pAllocator: *const abi::VkAllocationCallbacks,
                ),
                fails: never, on: fence, moves_ownership: true, undoes: true,
            },
            /// Waits for fences, every one or any, up to `timeout` nanoseconds: `TIMEOUT` is
            /// an answer.
            vkWaitForFences: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, fenceCount: u32, pFences: *const abi::VkFence,
                    waitAll: abi::VkBool32, timeout: u64,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, async_error: LOST, on: device, moves_ownership: false, may_wait: true,
            },
            /// Whether a fence is signalled: `SUCCESS`, or `NOT_READY`.
            vkGetFenceStatus: {
                signature: unsafe extern "C" fn(device: abi::VkDevice, fence: abi::VkFence) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_HOST_MEMORY, ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, async_error: LOST, on: fence, moves_ownership: false,
                poll: { empty: NOT_READY },
            },
            /// Unsignals fences.
            vkResetFences: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, fenceCount: u32, pFences: *const abi::VkFence,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_OUT_OF_DEVICE_MEMORY],
                misuse: MISUSE, on: device, moves_ownership: false,
            },
            /// Exports a fence as a descriptor: a sync file, or an opaque one.
            vkGetFenceFdKHR: {
                signature: unsafe extern "C" fn(
                    device: abi::VkDevice, pGetFdInfo: *const abi::VkFenceGetFdInfoKHR,
                    pFd: *mut c_int,
                ) -> abi::VkResult,
                fails: { code: negative },
                environmental: [ERROR_TOO_MANY_OBJECTS, ERROR_OUT_OF_HOST_MEMORY],
                misuse: MISUSE, on: device, moves_ownership: true, refused_writes: nothing,
            },
        },
    }],
}
