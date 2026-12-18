//! What the tests share: the instance, and a device per physical device with every extension
//! of [`Extensions`] it offers.

#![allow(dead_code, reason = "each test binary uses part of it")]

use core::time::Duration;

use devlib::test_util::absent;
use devlib_vulkan::{
    Device, DeviceSpec, Extensions, Instance, InstanceSpec, PhysicalDevice, QueueAsk, Select,
};
use worldports::{Clock, World};
use worldports_host::Host;

#[devlib::table(library = devlib_vulkan::Vulkan)]
pub struct Setup {
    vkCreateInstance: _,
}

/// The creation table, or `None` where the loader is absent.
pub fn setup() -> Option<devlib_vulkan::Bound<Host, &'static Setup>> {
    let deadline = Host.clock().now() + Duration::from_secs(10);
    Setup::resolve_by(&Host, deadline).ok()
}

/// An instance, or `None` (said) where the loader or a 1.3 driver is absent.
pub fn instance() -> Option<Instance<Host>> {
    let deadline = Host.clock().now() + Duration::from_secs(10);
    let setup = match Setup::resolve_by(&Host, deadline) {
        Ok(setup) => setup,
        Err(e) => {
            absent(&format!("the Vulkan loader: {e}"));
            return None;
        }
    };
    match Instance::new(&setup, InstanceSpec::default()) {
        Ok(instance) => Some(instance),
        Err(e) => {
            absent(&format!("a Vulkan 1.3 instance: {e}"));
            None
        }
    }
}

/// Every extension of `Extensions` the physical device offers.
pub fn offered<W: World>(gpu: &PhysicalDevice<W>) -> Extensions {
    let f = gpu.facts();
    Extensions {
        memory_fd: f.offers(c"VK_KHR_external_memory_fd"),
        dma_buf: f.offers(c"VK_EXT_external_memory_dma_buf"),
        host_pointer: f.offers(c"VK_EXT_external_memory_host"),
        drm_format_modifier: f.offers(c"VK_EXT_image_drm_format_modifier"),
        semaphore_fd: f.offers(c"VK_KHR_external_semaphore_fd"),
        fence_fd: f.offers(c"VK_KHR_external_fence_fd"),
        queue_family_foreign: f.offers(c"VK_EXT_queue_family_foreign"),
        memory_budget: f.offers(c"VK_EXT_memory_budget"),
    }
}

/// A device per physical device, each with queue 0 of family 0 and every extension offered.
pub fn devices(instance: &Instance<Host>) -> Vec<Device<Host>> {
    let n = instance.physical_devices().expect("the list").len();
    let devices: Vec<_> = (0..u32::try_from(n).expect("few"))
        .map(|i| {
            let gpu = PhysicalDevice::select(instance, Select::Index(i)).expect("listed");
            device_on(&gpu)
        })
        .collect();
    if devices.is_empty() {
        absent("a physical device");
    }
    devices
}

/// The name of the device's GPU, for messages.
pub fn name(device: &Device<Host>) -> &str {
    &device.physical().facts().name
}

/// Whether the device is the NVIDIA one, whose answers some tests name.
pub fn nvidia(device: &Device<Host>) -> bool {
    name(device).contains("NVIDIA")
}

/// A device on physical device `index`, as [`device_on`] makes it.
pub fn device(instance: &Instance<Host>, index: u32) -> Device<Host> {
    device_on(&PhysicalDevice::select(instance, Select::Index(index)).expect("listed"))
}

/// A device with queue 0 of family 0 and every extension offered.
pub fn device_on(gpu: &PhysicalDevice<Host>) -> Device<Host> {
    let spec = DeviceSpec {
        queues: &[QueueAsk {
            family: 0,
            count: 1,
        }],
        extensions: offered(gpu),
        ..DeviceSpec::default()
    };
    Device::new(gpu, spec).unwrap_or_else(|e| panic!("{}: {e}", gpu.facts().name))
}

/// The index of the NVIDIA device, where the loader lists one.
pub fn nvidia_index(instance: &Instance<Host>) -> Option<u32> {
    let n = u32::try_from(instance.physical_devices().expect("the list").len()).expect("few");
    (0..n).find(|&i| {
        PhysicalDevice::select(instance, Select::Index(i))
            .is_ok_and(|gpu| gpu.facts().name.contains("NVIDIA"))
    })
}

/// The index of llvmpipe, where the loader lists it.
pub fn llvmpipe_index(instance: &Instance<Host>) -> Option<u32> {
    let n = u32::try_from(instance.physical_devices().expect("the list").len()).expect("few");
    (0..n).find(|&i| {
        PhysicalDevice::select(instance, Select::Index(i))
            .is_ok_and(|gpu| gpu.facts().name.contains("llvmpipe"))
    })
}

/// Whether every 32-bit word of the `len` bytes at `at` is `word`.
///
/// # Safety
///
/// The `len` bytes at `at` are readable and nothing writes them during the call.
pub unsafe fn all_words(at: *const u8, len: usize, word: u32) -> bool {
    // SAFETY: the caller's contract.
    let bytes = unsafe { core::slice::from_raw_parts(at, len) };
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .all(|&w| u32::from_ne_bytes(w) == word)
}
