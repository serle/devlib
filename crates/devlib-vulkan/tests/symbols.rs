//! Each row is where the catalogue says: every function row is exported by `libvulkan.so.1`
//! under its name (resolved by name, in the loader's own object), and every slot is answered by
//! `vkGetDeviceProcAddr` on a device made with its extension, and is null on one made without.

mod common;

use devlib_vulkan::{Device, DeviceSpec, Extensions, PhysicalDevice, QueueAsk, Select, abi};
use worldports_host::Host;

#[devlib::table(library = devlib_vulkan::Vulkan)]
struct Functions {
    vkEnumerateInstanceExtensionProperties: _,
    vkCreateInstance: _,
    vkDestroyInstance: _,
    vkEnumeratePhysicalDevices: _,
    vkGetPhysicalDeviceProperties2: _,
    vkGetPhysicalDeviceMemoryProperties2: _,
    vkGetPhysicalDeviceQueueFamilyProperties2: _,
    vkGetPhysicalDeviceFeatures2: _,
    vkEnumerateDeviceExtensionProperties: _,
    vkGetPhysicalDeviceExternalBufferProperties: _,
    vkGetPhysicalDeviceExternalSemaphoreProperties: _,
    vkGetPhysicalDeviceFormatProperties2: _,
    vkGetPhysicalDeviceImageFormatProperties2: _,
    vkCreateDevice: _,
}

/// The core slots: answered on every device.
#[devlib::table(library = devlib_vulkan::Vulkan, per_handle(handle = abi::VkDevice))]
struct Core {
    vkDestroyDevice: _,
    vkDeviceWaitIdle: _,
    vkGetDeviceQueue2: _,
    vkGetDeviceBufferMemoryRequirements: _,
    vkAllocateMemory: _,
    vkFreeMemory: _,
    vkMapMemory: _,
    vkUnmapMemory: _,
    vkCreateBuffer: _,
    vkDestroyBuffer: _,
    vkBindBufferMemory2: _,
    vkCreateImage: _,
    vkDestroyImage: _,
    vkGetImageMemoryRequirements2: _,
    vkBindImageMemory2: _,
    vkGetImageSubresourceLayout: _,
    vkCreateSemaphore: _,
    vkDestroySemaphore: _,
    vkSignalSemaphore: _,
    vkWaitSemaphores: _,
    vkGetSemaphoreCounterValue: _,
    vkQueueSubmit2: _,
    vkQueueWaitIdle: _,
    vkCreateCommandPool: _,
    vkDestroyCommandPool: _,
    vkAllocateCommandBuffers: _,
    vkFreeCommandBuffers: _,
    vkBeginCommandBuffer: _,
    vkEndCommandBuffer: _,
    vkCmdPipelineBarrier2: _,
    vkCmdFillBuffer: _,
    vkCmdCopyBuffer: _,
    vkCmdCopyBufferToImage: _,
    vkCmdCopyImageToBuffer: _,
    vkCreateFence: _,
    vkDestroyFence: _,
    vkWaitForFences: _,
    vkGetFenceStatus: _,
    vkResetFences: _,
}

/// The extensions' slots: answered only on a device made with each.
#[devlib::table(library = devlib_vulkan::Vulkan, per_handle(handle = abi::VkDevice))]
struct Extended {
    vkGetMemoryFdKHR: Option<_>,
    vkGetMemoryFdPropertiesKHR: Option<_>,
    vkGetMemoryHostPointerPropertiesEXT: Option<_>,
    vkGetImageDrmFormatModifierPropertiesEXT: Option<_>,
    vkGetSemaphoreFdKHR: Option<_>,
    vkImportSemaphoreFdKHR: Option<_>,
    vkGetFenceFdKHR: Option<_>,
}

fn answered(table: &devlib_vulkan::Bound<Host, Extended>) -> [bool; 7] {
    use devlib_vulkan as vk;
    [
        table.offered::<vk::vkGetMemoryFdKHR>().is_some(),
        table.offered::<vk::vkGetMemoryFdPropertiesKHR>().is_some(),
        table
            .offered::<vk::vkGetMemoryHostPointerPropertiesEXT>()
            .is_some(),
        table
            .offered::<vk::vkGetImageDrmFormatModifierPropertiesEXT>()
            .is_some(),
        table.offered::<vk::vkGetSemaphoreFdKHR>().is_some(),
        table.offered::<vk::vkImportSemaphoreFdKHR>().is_some(),
        table.offered::<vk::vkGetFenceFdKHR>().is_some(),
    ]
}

#[test]
fn every_function_is_exported_and_every_slot_answered_with_its_extension_only() {
    let Some(instance) = common::instance() else {
        return;
    };
    assert_eq!(devlib_vulkan::Vulkan::PROTOTYPES.len(), 60);
    Functions::resolve(&Host).expect("14 functions, by name, in the loader's object");
    let n = instance.physical_devices().expect("the list").len();
    for i in 0..u32::try_from(n).expect("few") {
        let gpu = PhysicalDevice::select(&instance, Select::Index(i)).expect("listed");
        let all = common::offered(&gpu);
        for extensions in [Extensions::default(), all] {
            let device = Device::new(
                &gpu,
                DeviceSpec {
                    queues: &[QueueAsk {
                        family: 0,
                        count: 1,
                    }],
                    extensions,
                    ..DeviceSpec::default()
                },
            )
            .expect("a device");
            device.table::<Core>().expect("39 core slots");
            let got = answered(&device.table::<Extended>().expect("read"));
            let want = [
                extensions.memory_fd,
                extensions.memory_fd,
                extensions.host_pointer,
                extensions.drm_format_modifier,
                extensions.semaphore_fd,
                extensions.semaphore_fd,
                extensions.fence_fd,
            ];
            assert_eq!(got, want, "{}: {extensions:?}", gpu.facts().name);
        }
    }
}
