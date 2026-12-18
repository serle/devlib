//! The walk, on every physical device the loader lists: an instance; each device selected by
//! its UUID and by its index; every fact read; a logical device per physical device, with its
//! table read through `vkGetDeviceProcAddr`; its queues handed out once; and everything
//! destroyed in the order the counts force.
//!
//! No memory is allocated and no work is run. Where the loader or a physical device is absent,
//! the test says so and passes.

use devlib::test_util::absent;
use devlib::{LoadError, Version};
use devlib_vulkan::{
    self as vulkan, Device, DeviceSpec, Extensions, Instance, InstanceSpec, PhysicalDevice,
    QueueAsk, Refusal, Select,
};
use worldports::{Clock, World};
use worldports_host::Host;

#[devlib::table(library = devlib_vulkan::Vulkan)]
struct Setup {
    vkCreateInstance: _,
}

/// A device's own rows no owner covers, read per device.
#[devlib::table(library = devlib_vulkan::Vulkan, per_handle(handle = vulkan::abi::VkDevice))]
struct Record {
    vkCreateCommandPool: _,
    vkDestroyCommandPool: _,
    vkCmdPipelineBarrier2: _,
    vkQueueSubmit2: _,
    vkGetFenceFdKHR: Option<_>,
}

/// An extension's row, required: refused on a device made without it.
#[devlib::table(library = devlib_vulkan::Vulkan, per_handle(handle = vulkan::abi::VkDevice))]
struct FenceFd {
    vkGetFenceFdKHR: _,
}

fn instance() -> Option<Instance<Host>> {
    let deadline = Host.clock().now() + core::time::Duration::from_secs(10);
    let setup = match Setup::resolve_by(&Host, deadline) {
        Ok(setup) => setup,
        Err(e) => {
            absent(&format!("the Vulkan loader: {e}"));
            return None;
        }
    };
    match Instance::new(
        &setup,
        InstanceSpec {
            application: c"devices",
            ..InstanceSpec::default()
        },
    ) {
        Ok(instance) => Some(instance),
        Err(e) => {
            absent(&format!("a Vulkan 1.3 instance: {e}"));
            None
        }
    }
}

#[test]
fn every_physical_device_is_selected_read_made_and_ended_in_the_counts_order() {
    let Some(instance) = instance() else { return };
    let listed = instance.physical_devices().expect("the list");
    if listed.is_empty() {
        return absent("a physical device");
    }
    for i in 0..u32::try_from(listed.len()).expect("a few devices") {
        let by_index = PhysicalDevice::select(&instance, Select::Index(i)).expect("by index");
        let facts = by_index.facts().clone();
        let by_uuid =
            PhysicalDevice::select(&instance, Select::Uuid(facts.device_uuid)).expect("by UUID");
        assert_eq!(by_uuid.as_ptr(), by_index.as_ptr(), "{}", facts.name);
        assert!(
            facts.api >= Version::release("1.3"),
            "{}: {}",
            facts.name,
            facts.api
        );
        assert!(!facts.memory_types.0.is_empty() && !facts.heaps.is_empty());
        assert!(
            facts
                .memory_types
                .0
                .iter()
                .all(|t| (t.heap as usize) < facts.heaps.len())
        );
        assert!(facts.max_allocation >= 1 << 30, "{}", facts.max_allocation);
        assert!(facts.min_storage_offset_alignment.is_power_of_two());
        assert!(!facts.queue_families.is_empty() && !facts.extensions.is_empty());
        if facts.offers(c"VK_EXT_external_memory_host") {
            assert_eq!(
                facts.min_imported_host_pointer_alignment, 4096,
                "{}",
                facts.name
            );
        }
        assert!(
            facts.semaphore_exports.binary_sync_fd,
            "{}: both drivers offer it",
            facts.name
        );
        assert!(
            !facts.semaphore_exports.timeline_sync_fd,
            "{}: a sync file has no counter",
            facts.name
        );
        println!(
            "device: {} uuid {} driver {} api {} types {} heaps {} families {} exports {:?}",
            facts.name,
            facts.device_uuid,
            facts.driver_uuid,
            facts.api,
            facts.memory_types.0.len(),
            facts.heaps.len(),
            facts.queue_families.len(),
            facts.semaphore_exports,
        );

        let family = &facts.queue_families[0];
        let device = Device::new(
            &by_uuid,
            DeviceSpec {
                queues: &[QueueAsk {
                    family: 0,
                    count: family.count.min(2),
                }],
                extensions: Extensions {
                    semaphore_fd: true,
                    ..Extensions::default()
                },
                ..DeviceSpec::default()
            },
        )
        .unwrap_or_else(|e| panic!("{}: {e}", facts.name));
        let record = device.table::<Record>().expect("the core rows");
        assert!(
            record.offered::<vulkan::vkGetFenceFdKHR>().is_none(),
            "not enabled"
        );
        assert!(matches!(
            device.table::<FenceFd>().map_err(|e| e.error().clone()),
            Err(Refusal::Load(e)) if matches!(*e, LoadError::NotOffered {
                symbol: Some("vkGetFenceFdKHR"),
                ..
            })
        ));

        // A queue is handed out once, and comes back when dropped.
        let queue = device.queue(0, 0).expect("queue 0");
        let again = device.queue(0, 0).expect_err("taken");
        assert_eq!(again.error(), &Refusal::QueueTaken);
        assert_eq!(
            device.queue(0, 9).expect_err("past the count").error(),
            &Refusal::NoQueue
        );
        drop(queue);
        let queue = device.queue(0, 0).expect("given back");

        // The counts: the instance is held by both selections and the device's physical
        // device; the device by its queue.
        assert_eq!(device.counts(), 2);
        let device = device
            .destroy()
            .expect_err("the queue holds a count")
            .into_owner();
        drop(queue);
        let shared = instance.clone().destroy().expect_err("held");
        assert_eq!(shared.error(), &vulkan::NotEnded::Shared);
        drop(shared);
        device.destroy().expect("the last count");
        drop((by_index, by_uuid));
    }
    assert_eq!(instance.counts(), 1);
    instance.destroy().expect("the last count");
}

#[test]
fn a_device_no_one_has_is_refused_before_any_device_is_made() {
    let Some(instance) = instance() else { return };
    let none = PhysicalDevice::select(&instance, Select::Uuid(vulkan::Uuid([0xee; 16])));
    assert_eq!(
        none.err().map(|e| e.error().clone()),
        Some(Refusal::NoDevice)
    );
    let past = PhysicalDevice::select(&instance, Select::Index(99));
    assert_eq!(
        past.err().map(|e| e.error().clone()),
        Some(Refusal::NoDevice)
    );
    let Ok(gpu) = PhysicalDevice::select(&instance, Select::Index(0)) else {
        return absent("a physical device");
    };
    let families = gpu.facts().queue_families.len();
    let spec = DeviceSpec {
        queues: &[QueueAsk {
            family: u32::try_from(families).expect("few"),
            count: 1,
        }],
        ..DeviceSpec::default()
    };
    let refused = Device::new(&gpu, spec).expect_err("no such family");
    assert_eq!(refused.error(), &Refusal::NoQueue);
    assert_eq!(refused.into_spec().queues.len(), 1, "the spec comes back");
}
