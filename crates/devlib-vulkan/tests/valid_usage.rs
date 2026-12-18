//! The safe constructors refuse, before any call, the inputs Vulkan's valid usage forbids: a
//! queue family asked twice, free-form extensions, an empty allocation or buffer, a protected
//! or device-coherent memory type, and exports or semaphore handle types not offered together.
//! An extension is enabled with those it requires.

mod common;

use devlib::test_util::Watch;
use devlib_vulkan::{
    Binary, BinaryHandle, BinarySpec, BufferUse, Device, DeviceSpec, Extensions, InstanceSpec,
    Memory, MemorySpec, PhysicalDevice, QueueAsk, Refusal, Select, Semaphore, abi,
};

#[test]
fn a_safe_constructor_refuses_what_valid_usage_forbids() {
    let Some(instance) = common::instance() else {
        return;
    };
    let watch = Watch::family("vulkan");
    let n = instance.physical_devices().expect("the list").len();
    for index in 0..u32::try_from(n).expect("few") {
        let gpu = PhysicalDevice::select(&instance, Select::Index(index)).expect("listed");
        let name = gpu.facts().name.clone();
        let created = watch.of("vulkan.vkCreateDevice").entered;
        let one = QueueAsk {
            family: 0,
            count: 1,
        };
        let (pair, single) = ([one, one], [one]);
        let twice = Device::new(
            &gpu,
            DeviceSpec {
                queues: &pair,
                ..DeviceSpec::default()
            },
        );
        assert_eq!(
            twice.expect_err("a family twice").error(),
            &Refusal::NoQueue
        );
        let other = Device::new(
            &gpu,
            DeviceSpec {
                queues: &single,
                other_extensions: &[c"VK_KHR_external_memory_fd"],
                ..DeviceSpec::default()
            },
        );
        assert_eq!(
            other.map(drop).expect_err("free-form").error(),
            &Refusal::Unchecked
        );
        assert_eq!(
            watch.of("vulkan.vkCreateDevice").entered,
            created,
            "{name}: no call"
        );

        // A dma-buf export is enabled with the descriptor extension it requires.
        let offered = common::offered(&gpu);
        if offered.dma_buf {
            let device = Device::new(
                &gpu,
                DeviceSpec {
                    queues: &[one],
                    extensions: Extensions {
                        dma_buf: true,
                        ..Extensions::default()
                    },
                    ..DeviceSpec::default()
                },
            )
            .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(device.extensions().memory_fd, "{name}: its dependency");
        }

        let device = common::device(&instance, index);
        let empty = Memory::new(
            &device,
            MemorySpec {
                size: 0,
                memory_type: 0,
                exports: devlib_vulkan::Exports::empty(),
                mapped: false,
            },
        );
        assert_eq!(empty.expect_err("size 0").error(), &Refusal::Empty);
        let unoffered = gpu
            .facts()
            .memory_types
            .0
            .iter()
            .position(|t| t.properties.bits() & (32 | 64 | 128) != 0);
        if let Some(at) = unoffered {
            let protected = Memory::new(
                &device,
                MemorySpec {
                    size: 4096,
                    memory_type: u32::try_from(at).expect("few"),
                    exports: devlib_vulkan::Exports::empty(),
                    mapped: false,
                },
            );
            assert_eq!(
                protected.expect_err("a protected type").error(),
                &Refusal::NoMemoryType
            );
        }

        let buffer = BufferUse {
            size: 4096,
            ..BufferUse::storage()
        };
        assert!(device.buffer_requirements(&buffer).is_ok());
        let none = BufferUse { size: 0, ..buffer };
        assert_eq!(device.buffer_requirements(&none), Err(Refusal::Empty));
        let unused = BufferUse {
            usage: abi::VkBufferUsageFlags(0),
            ..buffer
        };
        assert_eq!(device.buffer_requirements(&unused), Err(Refusal::Empty));
        let concurrent = BufferUse {
            sharing: abi::VkSharingMode::CONCURRENT,
            ..buffer
        };
        assert_eq!(
            device.buffer_requirements(&concurrent),
            Err(Refusal::NoQueue)
        );

        // A binary semaphore asks both types only where they go together; else the spec names
        // one.
        let exports = gpu.facts().semaphore_exports;
        let both = Semaphore::<_, Binary>::new(
            &device,
            BinarySpec {
                exportable: true,
                only: None,
            },
        );
        let both_offered = exports.binary_opaque_fd && exports.binary_sync_fd;
        if both_offered && !exports.binary_both {
            assert_eq!(
                both.expect_err("not together").error(),
                &Refusal::NotExportable
            );
        } else if exports.binary_opaque_fd || exports.binary_sync_fd {
            both.unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        if exports.binary_sync_fd {
            Semaphore::<_, Binary>::new(
                &device,
                BinarySpec {
                    exportable: true,
                    only: Some(BinaryHandle::SyncFile),
                },
            )
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        println!(
            "valid usage: {name}: binary opaque {} sync {} together {}; an unoffered type {}",
            exports.binary_opaque_fd,
            exports.binary_sync_fd,
            exports.binary_both,
            unoffered.is_some()
        );
    }

    // An instance's free-form extensions too.
    let setup = common::setup().expect("the loader, as above");
    let refused = devlib_vulkan::Instance::new(
        &setup,
        InstanceSpec {
            extensions: &[c"VK_KHR_surface"],
            ..InstanceSpec::default()
        },
    );
    assert_eq!(refused.expect_err("free-form").error(), &Refusal::Unchecked);
}
