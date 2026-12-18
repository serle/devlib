//! Each row's refusable codes against the registry: every code a test may ask a row for is one
//! of `vk.xml`'s `errorcodes` for its command, or marked `observed:` in the catalogue. Where the
//! registry is not installed, the test says so and passes.

use std::collections::HashMap;

use devlib::test_util::absent;
use worldports::LibraryCall;

const REGISTRY: &str = "/usr/share/vulkan/registry/vk.xml";

/// Each command's `errorcodes`, by its name, less the `VK_` prefix.
fn errorcodes(xml: &str) -> HashMap<String, Vec<String>> {
    let mut by_name = HashMap::new();
    for command in xml.split("<command").skip(1) {
        let Some(head) = command.split('>').next() else {
            continue;
        };
        let codes: Vec<String> = head
            .split("errorcodes=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .map(|list| {
                list.split(',')
                    .map(|c| c.trim_start_matches("VK_").to_owned())
                    .collect()
            })
            .unwrap_or_default();
        let Some(name) = command
            .split("<proto>")
            .nth(1)
            .and_then(|proto| proto.split("<name>").nth(1))
            .and_then(|rest| rest.split("</name>").next())
        else {
            continue;
        };
        if command
            .split("</command>")
            .next()
            .is_some_and(|c| c.contains("api=\"vulkansc\"") && !c.contains("api=\"vulkan\""))
        {
            continue;
        }
        by_name.entry(name.to_owned()).or_insert(codes);
    }
    by_name
}

/// A row's refusable codes, by name.
fn codes<C: LibraryCall>() -> (&'static str, Vec<&'static str>) {
    let entry = C::ENTRY.trim_start_matches("vulkan.");
    (entry, C::CODES.iter().map(|(name, _)| *name).collect())
}

#[test]
fn every_refusable_code_is_the_registrys_or_observed() {
    let Ok(xml) = std::fs::read_to_string(REGISTRY) else {
        return absent("the Vulkan registry, vk.xml");
    };
    let registry = errorcodes(&xml);
    use devlib_vulkan as vk;
    let rows = [
        codes::<vk::vkEnumerateInstanceExtensionProperties>(),
        codes::<vk::vkCreateInstance>(),
        codes::<vk::vkEnumeratePhysicalDevices>(),
        codes::<vk::vkEnumerateDeviceExtensionProperties>(),
        codes::<vk::vkCreateDevice>(),
        codes::<vk::vkDeviceWaitIdle>(),
        codes::<vk::vkAllocateMemory>(),
        codes::<vk::vkMapMemory>(),
        codes::<vk::vkGetMemoryFdKHR>(),
        codes::<vk::vkGetMemoryFdPropertiesKHR>(),
        codes::<vk::vkGetMemoryHostPointerPropertiesEXT>(),
        codes::<vk::vkCreateBuffer>(),
        codes::<vk::vkBindBufferMemory2>(),
        codes::<vk::vkGetPhysicalDeviceImageFormatProperties2>(),
        codes::<vk::vkCreateImage>(),
        codes::<vk::vkBindImageMemory2>(),
        codes::<vk::vkGetImageDrmFormatModifierPropertiesEXT>(),
        codes::<vk::vkCreateSemaphore>(),
        codes::<vk::vkGetSemaphoreFdKHR>(),
        codes::<vk::vkImportSemaphoreFdKHR>(),
        codes::<vk::vkSignalSemaphore>(),
        codes::<vk::vkWaitSemaphores>(),
        codes::<vk::vkGetSemaphoreCounterValue>(),
        codes::<vk::vkQueueSubmit2>(),
        codes::<vk::vkQueueWaitIdle>(),
        codes::<vk::vkCreateCommandPool>(),
        codes::<vk::vkAllocateCommandBuffers>(),
        codes::<vk::vkBeginCommandBuffer>(),
        codes::<vk::vkEndCommandBuffer>(),
        codes::<vk::vkCreateFence>(),
        codes::<vk::vkWaitForFences>(),
        codes::<vk::vkGetFenceStatus>(),
        codes::<vk::vkResetFences>(),
        codes::<vk::vkGetFenceFdKHR>(),
    ];
    // The one code seen on a real device that the registry does not list for its row.
    let observed = [("vkImportSemaphoreFdKHR", "ERROR_INITIALIZATION_FAILED")];
    let mut checked = 0;
    for (entry, row) in rows {
        let listed = registry
            .get(entry)
            .unwrap_or_else(|| panic!("{entry} is a command of the registry"));
        for code in row {
            assert!(
                listed.iter().any(|l| l == code) || observed.contains(&(entry, code)),
                "{entry}: {code} is neither in vk.xml's errorcodes {listed:?} nor observed"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 78, "every refusable code of the 34 rows");
    // And every void row is one the registry gives no error code.
    let void: Vec<_> = devlib_vulkan::Vulkan::PROTOTYPES
        .iter()
        .filter(|r| r.returned == "()")
        .collect();
    assert_eq!(void.len(), 26, "the rows that return nothing");
    for row in void {
        let listed = registry.get(row.name).map_or(0, Vec::len);
        assert_eq!(listed, 0, "{} returns nothing", row.name);
    }
}
