//! The C types as declared here against the installed `vulkan_core.h`: a probe built by the
//! host's C compiler prints each size, alignment, field offset and constant, and every line
//! matches what Rust has. Where the header or a compiler is absent, the test says so and passes.

use std::path::Path;

use devlib::test_util::{Headers, absent};
use devlib_vulkan::abi::{self, HEADERS, TYPES};

#[test]
fn every_type_is_laid_out_as_the_installed_header_has_it() {
    let headers = Headers {
        family: "vulkan",
        dir: Path::new(env!("CARGO_TARGET_TMPDIR")),
        headers: HEADERS,
        flags: &[],
    };
    match headers.layouts(&TYPES) {
        Ok(lines) => assert_eq!(lines, 1078, "every type, field and constant"),
        Err(skipped) => absent(&skipped.to_string()),
    }
}

/// The sizes the design measured with a C compiler, which hold with no header installed.
#[test]
fn the_structures_have_the_sizes_c_gives_them() {
    let sized = [
        ("VkApplicationInfo", size_of::<abi::VkApplicationInfo>(), 48),
        (
            "VkInstanceCreateInfo",
            size_of::<abi::VkInstanceCreateInfo>(),
            64,
        ),
        (
            "VkPhysicalDeviceProperties2",
            size_of::<abi::VkPhysicalDeviceProperties2>(),
            840,
        ),
        (
            "VkPhysicalDeviceIDProperties",
            size_of::<abi::VkPhysicalDeviceIDProperties>(),
            64,
        ),
        (
            "VkPhysicalDeviceMemoryProperties2",
            size_of::<abi::VkPhysicalDeviceMemoryProperties2>(),
            536,
        ),
        (
            "VkQueueFamilyProperties2",
            size_of::<abi::VkQueueFamilyProperties2>(),
            40,
        ),
        (
            "VkPhysicalDeviceVulkan12Features",
            size_of::<abi::VkPhysicalDeviceVulkan12Features>(),
            208,
        ),
        (
            "VkPhysicalDeviceVulkan13Features",
            size_of::<abi::VkPhysicalDeviceVulkan13Features>(),
            80,
        ),
        (
            "VkDeviceCreateInfo",
            size_of::<abi::VkDeviceCreateInfo>(),
            72,
        ),
        (
            "VkDeviceQueueCreateInfo",
            size_of::<abi::VkDeviceQueueCreateInfo>(),
            40,
        ),
        (
            "VkMemoryAllocateInfo",
            size_of::<abi::VkMemoryAllocateInfo>(),
            32,
        ),
        (
            "VkImportMemoryHostPointerInfoEXT",
            size_of::<abi::VkImportMemoryHostPointerInfoEXT>(),
            32,
        ),
        (
            "VkBufferCreateInfo",
            size_of::<abi::VkBufferCreateInfo>(),
            56,
        ),
        (
            "VkMemoryRequirements2",
            size_of::<abi::VkMemoryRequirements2>(),
            40,
        ),
        (
            "VkSemaphoreWaitInfo",
            size_of::<abi::VkSemaphoreWaitInfo>(),
            40,
        ),
        (
            "VkBufferMemoryBarrier2",
            size_of::<abi::VkBufferMemoryBarrier2>(),
            80,
        ),
        ("VkDependencyInfo", size_of::<abi::VkDependencyInfo>(), 64),
        ("VkSubmitInfo2", size_of::<abi::VkSubmitInfo2>(), 64),
        (
            "VkSemaphoreSubmitInfo",
            size_of::<abi::VkSemaphoreSubmitInfo>(),
            48,
        ),
    ];
    for (name, ours, theirs) in sized {
        assert_eq!(ours, theirs, "{name}");
    }
    assert_eq!(
        core::mem::offset_of!(abi::VkPhysicalDeviceIDProperties, deviceUUID),
        16
    );
    assert_eq!(
        core::mem::offset_of!(abi::VkPhysicalDeviceIDProperties, driverUUID),
        32
    );
}
