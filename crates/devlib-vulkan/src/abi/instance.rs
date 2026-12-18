// Copyright 2015-2026 The Khronos Group Inc.
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The instance, and the device made from a physical device: transcribed from `vk.xml` 1.4.341.
//! The physical device's answers are in `physical`, formats in `format`.

#![expect(
    missing_docs,
    reason = "each field and constant keeps the specification's name, and its meaning is the specification's"
)]

use core::ffi::{c_char, c_int, c_void};

use super::*; // the C types of the other groups, by their C names

devlib::abi! {
    /// Which structure a chained structure is: the first field of each.
    #[abi(c = "VkStructureType", prefix = "VK_STRUCTURE_TYPE_")]
    #[repr(transparent)]
    pub struct VkStructureType(pub c_int);

    impl VkStructureType {
        pub const APPLICATION_INFO: Self = Self(0);
        pub const INSTANCE_CREATE_INFO: Self = Self(1);
        pub const DEVICE_QUEUE_CREATE_INFO: Self = Self(2);
        pub const DEVICE_CREATE_INFO: Self = Self(3);
        pub const MEMORY_ALLOCATE_INFO: Self = Self(5);
        pub const FENCE_CREATE_INFO: Self = Self(8);
        pub const SEMAPHORE_CREATE_INFO: Self = Self(9);
        pub const BUFFER_CREATE_INFO: Self = Self(12);
        pub const IMAGE_CREATE_INFO: Self = Self(14);
        pub const COMMAND_POOL_CREATE_INFO: Self = Self(39);
        pub const COMMAND_BUFFER_ALLOCATE_INFO: Self = Self(40);
        pub const COMMAND_BUFFER_INHERITANCE_INFO: Self = Self(41);
        pub const COMMAND_BUFFER_BEGIN_INFO: Self = Self(42);
        pub const PHYSICAL_DEVICE_VULKAN_1_2_FEATURES: Self = Self(51);
        pub const PHYSICAL_DEVICE_VULKAN_1_3_FEATURES: Self = Self(53);
        pub const PHYSICAL_DEVICE_FEATURES_2: Self = Self(1000059000);
        pub const PHYSICAL_DEVICE_PROPERTIES_2: Self = Self(1000059001);
        pub const FORMAT_PROPERTIES_2: Self = Self(1000059002);
        pub const IMAGE_FORMAT_PROPERTIES_2: Self = Self(1000059003);
        pub const PHYSICAL_DEVICE_IMAGE_FORMAT_INFO_2: Self = Self(1000059004);
        pub const QUEUE_FAMILY_PROPERTIES_2: Self = Self(1000059005);
        pub const PHYSICAL_DEVICE_MEMORY_PROPERTIES_2: Self = Self(1000059006);
        pub const PHYSICAL_DEVICE_EXTERNAL_IMAGE_FORMAT_INFO: Self = Self(1000071000);
        pub const EXTERNAL_IMAGE_FORMAT_PROPERTIES: Self = Self(1000071001);
        pub const PHYSICAL_DEVICE_EXTERNAL_BUFFER_INFO: Self = Self(1000071002);
        pub const EXTERNAL_BUFFER_PROPERTIES: Self = Self(1000071003);
        pub const PHYSICAL_DEVICE_ID_PROPERTIES: Self = Self(1000071004);
        pub const EXTERNAL_MEMORY_BUFFER_CREATE_INFO: Self = Self(1000072000);
        pub const EXTERNAL_MEMORY_IMAGE_CREATE_INFO: Self = Self(1000072001);
        pub const EXPORT_MEMORY_ALLOCATE_INFO: Self = Self(1000072002);
        pub const IMPORT_MEMORY_FD_INFO_KHR: Self = Self(1000074000);
        pub const MEMORY_FD_PROPERTIES_KHR: Self = Self(1000074001);
        pub const MEMORY_GET_FD_INFO_KHR: Self = Self(1000074002);
        pub const PHYSICAL_DEVICE_EXTERNAL_SEMAPHORE_INFO: Self = Self(1000076000);
        pub const EXTERNAL_SEMAPHORE_PROPERTIES: Self = Self(1000076001);
        pub const EXPORT_SEMAPHORE_CREATE_INFO: Self = Self(1000077000);
        pub const IMPORT_SEMAPHORE_FD_INFO_KHR: Self = Self(1000079000);
        pub const SEMAPHORE_GET_FD_INFO_KHR: Self = Self(1000079001);
        pub const EXPORT_FENCE_CREATE_INFO: Self = Self(1000113000);
        pub const FENCE_GET_FD_INFO_KHR: Self = Self(1000115001);
        pub const MEMORY_DEDICATED_ALLOCATE_INFO: Self = Self(1000127001);
        pub const DEVICE_QUEUE_INFO_2: Self = Self(1000145003);
        pub const IMAGE_MEMORY_REQUIREMENTS_INFO_2: Self = Self(1000146001);
        pub const MEMORY_REQUIREMENTS_2: Self = Self(1000146003);
        pub const BIND_BUFFER_MEMORY_INFO: Self = Self(1000157000);
        pub const BIND_IMAGE_MEMORY_INFO: Self = Self(1000157001);
        pub const DRM_FORMAT_MODIFIER_PROPERTIES_LIST_EXT: Self = Self(1000158000);
        pub const PHYSICAL_DEVICE_IMAGE_DRM_FORMAT_MODIFIER_INFO_EXT: Self = Self(1000158002);
        pub const IMAGE_DRM_FORMAT_MODIFIER_LIST_CREATE_INFO_EXT: Self = Self(1000158003);
        pub const IMAGE_DRM_FORMAT_MODIFIER_PROPERTIES_EXT: Self = Self(1000158005);
        pub const PHYSICAL_DEVICE_MAINTENANCE_3_PROPERTIES: Self = Self(1000168000);
        pub const IMPORT_MEMORY_HOST_POINTER_INFO_EXT: Self = Self(1000178000);
        pub const MEMORY_HOST_POINTER_PROPERTIES_EXT: Self = Self(1000178001);
        pub const PHYSICAL_DEVICE_EXTERNAL_MEMORY_HOST_PROPERTIES_EXT: Self = Self(1000178002);
        pub const SEMAPHORE_TYPE_CREATE_INFO: Self = Self(1000207002);
        pub const SEMAPHORE_WAIT_INFO: Self = Self(1000207004);
        pub const SEMAPHORE_SIGNAL_INFO: Self = Self(1000207005);
        pub const PHYSICAL_DEVICE_MEMORY_BUDGET_PROPERTIES_EXT: Self = Self(1000237000);
        pub const MEMORY_BARRIER_2: Self = Self(1000314000);
        pub const BUFFER_MEMORY_BARRIER_2: Self = Self(1000314001);
        pub const IMAGE_MEMORY_BARRIER_2: Self = Self(1000314002);
        pub const DEPENDENCY_INFO: Self = Self(1000314003);
        pub const SUBMIT_INFO_2: Self = Self(1000314004);
        pub const SEMAPHORE_SUBMIT_INFO: Self = Self(1000314005);
        pub const COMMAND_BUFFER_SUBMIT_INFO: Self = Self(1000314006);
        pub const DEVICE_BUFFER_MEMORY_REQUIREMENTS: Self = Self(1000413002);
    }

    /// What kind of device a physical device is.
    #[abi(c = "VkPhysicalDeviceType", prefix = "VK_PHYSICAL_DEVICE_TYPE_")]
    #[repr(transparent)]
    pub struct VkPhysicalDeviceType(pub c_int);

    impl VkPhysicalDeviceType {
        pub const OTHER: Self = Self(0);
        pub const INTEGRATED_GPU: Self = Self(1);
        pub const DISCRETE_GPU: Self = Self(2);
        pub const VIRTUAL_GPU: Self = Self(3);
        pub const CPU: Self = Self(4);
    }

    /// How an instance is made; this crate asks for none.
    #[abi(c = "VkInstanceCreateFlags", flags, prefix = "VK_INSTANCE_CREATE_")]
    #[repr(transparent)]
    pub struct VkInstanceCreateFlags(pub u32);

    /// Reserved: zero.
    #[abi(c = "VkDeviceCreateFlags", flags, prefix = "VK_DEVICE_CREATE_")]
    #[repr(transparent)]
    pub struct VkDeviceCreateFlags(pub u32);

    /// How a device's queues are made; this crate asks for none.
    #[abi(c = "VkDeviceQueueCreateFlags", flags, prefix = "VK_DEVICE_QUEUE_CREATE_")]
    #[repr(transparent)]
    pub struct VkDeviceQueueCreateFlags(pub u32);

    impl VkDeviceQueueCreateFlags {
        pub const PROTECTED_BIT: Self = Self(1);
    }

    /// What a queue family's queues can do.
    #[abi(c = "VkQueueFlags", flags, prefix = "VK_QUEUE_")]
    #[repr(transparent)]
    pub struct VkQueueFlags(pub u32);

    impl VkQueueFlags {
        pub const GRAPHICS_BIT: Self = Self(1);
        pub const COMPUTE_BIT: Self = Self(2);
        pub const TRANSFER_BIT: Self = Self(4);
        pub const SPARSE_BINDING_BIT: Self = Self(8);
        pub const PROTECTED_BIT: Self = Self(16);
    }

    /// What a memory type is: where it lives and how the host sees it.
    #[abi(c = "VkMemoryPropertyFlags", flags, prefix = "VK_MEMORY_PROPERTY_")]
    #[repr(transparent)]
    pub struct VkMemoryPropertyFlags(pub u32);

    impl VkMemoryPropertyFlags {
        pub const DEVICE_LOCAL_BIT: Self = Self(1);
        pub const HOST_VISIBLE_BIT: Self = Self(2);
        pub const HOST_COHERENT_BIT: Self = Self(4);
        pub const HOST_CACHED_BIT: Self = Self(8);
        pub const LAZILY_ALLOCATED_BIT: Self = Self(16);
        pub const PROTECTED_BIT: Self = Self(32);
    }

    /// What a memory heap is.
    #[abi(c = "VkMemoryHeapFlags", flags, prefix = "VK_MEMORY_HEAP_")]
    #[repr(transparent)]
    pub struct VkMemoryHeapFlags(pub u32);

    impl VkMemoryHeapFlags {
        pub const DEVICE_LOCAL_BIT: Self = Self(1);
        pub const MULTI_INSTANCE_BIT: Self = Self(2);
    }

    /// Sample counts, as a set.
    #[abi(c = "VkSampleCountFlags", flags, prefix = "VK_SAMPLE_COUNT_")]
    #[repr(transparent)]
    pub struct VkSampleCountFlags(pub u32);

    impl VkSampleCountFlags {
        #[abi(c = "VK_SAMPLE_COUNT_1_BIT")]
        pub const SAMPLE_COUNT_1_BIT: Self = Self(1);
        #[abi(c = "VK_SAMPLE_COUNT_2_BIT")]
        pub const SAMPLE_COUNT_2_BIT: Self = Self(2);
        #[abi(c = "VK_SAMPLE_COUNT_4_BIT")]
        pub const SAMPLE_COUNT_4_BIT: Self = Self(4);
        #[abi(c = "VK_SAMPLE_COUNT_8_BIT")]
        pub const SAMPLE_COUNT_8_BIT: Self = Self(8);
        #[abi(c = "VK_SAMPLE_COUNT_16_BIT")]
        pub const SAMPLE_COUNT_16_BIT: Self = Self(16);
        #[abi(c = "VK_SAMPLE_COUNT_32_BIT")]
        pub const SAMPLE_COUNT_32_BIT: Self = Self(32);
        #[abi(c = "VK_SAMPLE_COUNT_64_BIT")]
        pub const SAMPLE_COUNT_64_BIT: Self = Self(64);
    }

    /// Who the program is, and the API version it uses.
    #[abi(c = "VkApplicationInfo")]
    #[repr(C)]
    pub struct VkApplicationInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub pApplicationName: *const c_char,
        pub applicationVersion: u32,
        pub pEngineName: *const c_char,
        pub engineVersion: u32,
        pub apiVersion: u32,
    }

    /// What `vkCreateInstance` makes.
    #[abi(c = "VkInstanceCreateInfo")]
    #[repr(C)]
    pub struct VkInstanceCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkInstanceCreateFlags,
        pub pApplicationInfo: *const VkApplicationInfo,
        pub enabledLayerCount: u32,
        /// Ordered list of layer names to be enabled.
        pub ppEnabledLayerNames: *const *const c_char,
        pub enabledExtensionCount: u32,
        /// Extension names to be enabled.
        pub ppEnabledExtensionNames: *const *const c_char,
    }

    /// An extension, by name and version.
    #[abi(c = "VkExtensionProperties")]
    #[repr(C)]
    pub struct VkExtensionProperties {
        /// Extension name.
        pub extensionName: [c_char; 256],
        /// Version of the extension specification implemented.
        pub specVersion: u32,
    }

    /// The queues of one family a device is made with.
    #[abi(c = "VkDeviceQueueCreateInfo")]
    #[repr(C)]
    pub struct VkDeviceQueueCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkDeviceQueueCreateFlags,
        pub queueFamilyIndex: u32,
        pub queueCount: u32,
        pub pQueuePriorities: *const f32,
    }

    /// What `vkCreateDevice` makes.
    #[abi(c = "VkDeviceCreateInfo")]
    #[repr(C)]
    pub struct VkDeviceCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkDeviceCreateFlags,
        pub queueCreateInfoCount: u32,
        pub pQueueCreateInfos: *const VkDeviceQueueCreateInfo,
        pub enabledLayerCount: u32,
        /// Ordered list of layer names to be enabled.
        pub ppEnabledLayerNames: *const *const c_char,
        pub enabledExtensionCount: u32,
        pub ppEnabledExtensionNames: *const *const c_char,
        pub pEnabledFeatures: *const VkPhysicalDeviceFeatures,
    }

    /// Which queue `vkGetDeviceQueue2` answers.
    #[abi(c = "VkDeviceQueueInfo2")]
    #[repr(C)]
    pub struct VkDeviceQueueInfo2 {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkDeviceQueueCreateFlags,
        pub queueFamilyIndex: u32,
        pub queueIndex: u32,
    }
}

impl VkApplicationInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkApplicationInfo { field, ..VkApplicationInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::APPLICATION_INFO,
            ..Self::default()
        }
    }
}

impl VkInstanceCreateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkInstanceCreateInfo { field, ..VkInstanceCreateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::INSTANCE_CREATE_INFO,
            ..Self::default()
        }
    }
}

impl VkDeviceQueueCreateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkDeviceQueueCreateInfo { field, ..VkDeviceQueueCreateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::DEVICE_QUEUE_CREATE_INFO,
            ..Self::default()
        }
    }
}

impl VkDeviceCreateInfo {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkDeviceCreateInfo { field, ..VkDeviceCreateInfo::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::DEVICE_CREATE_INFO,
            ..Self::default()
        }
    }
}

impl VkDeviceQueueInfo2 {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkDeviceQueueInfo2 { field, ..VkDeviceQueueInfo2::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::DEVICE_QUEUE_INFO_2,
            ..Self::default()
        }
    }
}
