//! Images with format modifiers on every device that has them: each modifier the driver lists
//! for a format makes an image whose modifier, planes and dma-buf are told; one the list holds
//! but the device does not make is left out; what valid usage forbids is refused before any
//! call; and an image refused at any step leaves nothing behind.

mod common;

use devlib::test_util::{Watch, absent};
use devlib_vulkan::{
    Device, DeviceSpec, Exports, Extensions, Image, ImageSpec, Instance, InstanceSpec, NotEnded,
    PhysicalDevice, Properties, QueueAsk, Refusal, Select, abi,
};
use worldports::{DescriptorKind, Os, World};
use worldports_host::{Host, observed};

const BGRA: abi::VkFormat = abi::VkFormat::B8G8R8A8_UNORM;
/// A modifier no vendor gives out (`DRM_FORMAT_MOD_INVALID`).
const NONE: u64 = 0x00ff_ffff_ffff_ffff;

fn spec(modifiers: &[u64]) -> ImageSpec<'_> {
    ImageSpec {
        format: BGRA,
        width: 1600,
        height: 900,
        usage: abi::VkImageUsageFlags::TRANSFER_DST_BIT | abi::VkImageUsageFlags::TRANSFER_SRC_BIT,
        modifiers,
        exports: Exports::DMA_BUF,
        wanted: Properties::DEVICE_LOCAL,
    }
}

#[test]
fn each_modifier_the_driver_lists_makes_an_image_that_leaves_as_a_dma_buf() {
    let Some(instance) = common::instance() else {
        return;
    };
    for device in common::devices(&instance) {
        let name = common::name(&device).to_owned();
        let listed = match device.physical().format_modifiers(BGRA) {
            Ok(listed) => listed,
            Err(e) => {
                assert!(matches!(e, Refusal::NotOffered(_)), "{name}: {e}");
                absent(&format!("format modifiers on {name}"));
                continue;
            }
        };
        let all: Vec<u64> = listed.iter().map(|m| m.modifier).collect();
        assert!(all.contains(&0), "{name}: linear is one of {all:x?}");
        let suits = match device.image_modifiers(&spec(&all)) {
            Ok(suits) => suits,
            Err(e) => {
                assert_eq!(e, Refusal::NotExportable, "{name}");
                println!("images: {name} exports none of {} modifiers", all.len());
                continue;
            }
        };
        let before = device.allocations();
        for &modifier in &suits {
            let list = [NONE, modifier];
            let image = Image::new(&device, spec(&list)).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(
                image.modifier(),
                modifier,
                "{name}: the only one that suits"
            );
            let planes = listed
                .iter()
                .find(|m| m.modifier == modifier)
                .map(|m| m.planes as usize);
            assert_eq!(Some(image.planes().len()), planes, "{name}");
            let first = image.planes()[0];
            if modifier == 0 {
                assert!(first.pitch >= 1600 * 4, "{name}: a row holds its texels");
                assert!(
                    first.offset + first.pitch * 900 <= image.memory().len(),
                    "{name}"
                );
            }
            let buf = image.memory().export_dma_buf().expect("exported");
            let kind = Host.os().descriptor_kind(&buf).expect("its kind");
            assert_eq!(kind, DescriptorKind::DmaBuf, "{name}");
            assert_eq!(
                image
                    .memory()
                    .export_opaque_fd()
                    .expect_err("not asked")
                    .error(),
                &Refusal::NotExportable
            );
            println!(
                "images: {name} {modifier:#018x} {:?} in {} bytes",
                image.planes(),
                image.memory().len()
            );
        }
        let picked = Image::new(&device, spec(&suits)).expect("one of them");
        assert!(suits.contains(&picked.modifier()), "{name}");
        println!("images: {name} picks {:#x} of all", picked.modifier());

        // The last count ends it; a clone of its memory outlives it.
        let twin = picked.clone();
        let picked = picked.destroy().expect_err("a clone holds it");
        assert_eq!(picked.error(), &NotEnded::Shared);
        drop(twin);
        let memory = picked.into_owner().memory().clone();
        assert_eq!(memory.counts(), 1, "{name}: the image went, with its count");
        drop(memory);
        assert_eq!(device.allocations(), before, "{name}: every one freed");
    }
}

#[test]
fn what_no_image_can_be_made_of_is_refused_before_any_call() {
    let Some(instance) = common::instance() else {
        return;
    };
    for device in common::devices(&instance) {
        if !device.extensions().drm_format_modifier {
            continue;
        }
        let why = |spec: ImageSpec<'_>| {
            Image::new(&device, spec)
                .map(drop)
                .expect_err("refused")
                .into_parts()
                .1
        };
        let linear = spec(&[0]);
        assert_eq!(why(ImageSpec { width: 0, ..linear }), Refusal::Empty);
        assert_eq!(why(spec(&[])), Refusal::Empty);
        let transient = abi::VkImageUsageFlags::TRANSIENT_ATTACHMENT_BIT;
        assert_eq!(
            why(ImageSpec {
                usage: transient,
                ..linear
            }),
            Refusal::UnknownUsage(transient.0)
        );
        let format = abi::VkFormat(1_000_156_000);
        assert_eq!(
            why(ImageSpec { format, ..linear }),
            Refusal::UnknownFormat(format.0)
        );
        // Asked of the driver, and none suits: too wide, or a modifier nobody has.
        let wide = ImageSpec {
            width: u32::MAX,
            exports: Exports::empty(),
            ..linear
        };
        assert_eq!(why(wide), Refusal::NoModifier);
        assert_eq!(why(spec(&[NONE])), Refusal::NoModifier);

        let gpu = device.physical();
        let plain = Device::new(
            gpu,
            DeviceSpec {
                queues: &[QueueAsk {
                    family: 0,
                    count: 1,
                }],
                ..DeviceSpec::default()
            },
        )
        .expect("a device with no extension");
        let refused = Image::new(&plain, linear).expect_err("not enabled");
        assert_eq!(
            refused.error(),
            &Refusal::NotEnabled(c"VK_EXT_image_drm_format_modifier")
        );
        let modifiers_only = Extensions {
            drm_format_modifier: true,
            ..Extensions::default()
        };
        let plain = Device::new(
            gpu,
            DeviceSpec {
                queues: &[QueueAsk {
                    family: 0,
                    count: 1,
                }],
                extensions: modifiers_only,
                ..DeviceSpec::default()
            },
        )
        .expect("a device that exports nothing");
        let refused = Image::new(&plain, linear).expect_err("not enabled");
        assert_eq!(
            refused.error(),
            &Refusal::NotEnabled(c"VK_EXT_external_memory_dma_buf")
        );
    }
}

#[test]
fn an_image_refused_at_any_step_leaves_nothing_behind() {
    let watch = Watch::family("vulkan");
    let w = observed! { observer: watch.clone() };
    let Ok(setup) = common::Setup::resolve(&w) else {
        return absent("the Vulkan loader");
    };
    let Ok(instance) = Instance::new(&setup, InstanceSpec::default()) else {
        return absent("a Vulkan 1.3 instance");
    };
    let n = instance.physical_devices().expect("the list").len();
    for i in 0..u32::try_from(n).expect("few") {
        let gpu = PhysicalDevice::select(&instance, Select::Index(i)).expect("listed");
        let extensions = common::offered(&gpu);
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
        if !extensions.drm_format_modifier || device.image_modifiers(&spec(&[0])).is_err() {
            continue;
        }
        // The call refused, and how many images were made and destroyed before the refusal came
        // back.
        let steps = [
            ("vulkan.vkGetPhysicalDeviceImageFormatProperties2", 0),
            ("vulkan.vkCreateImage", 0),
            ("vulkan.vkAllocateMemory", 1),
            ("vulkan.vkBindImageMemory2", 1),
            ("vulkan.vkGetImageDrmFormatModifierPropertiesEXT", 1),
        ];
        let counts = device.counts();
        for (entry, made) in steps {
            watch.reset();
            watch.refuse(entry, "ERROR_OUT_OF_HOST_MEMORY");
            let refused = Image::new(&device, spec(&[0])).expect_err("refused");
            assert_eq!(
                refused.error(),
                &Refusal::Vulkan(abi::VkResult::ERROR_OUT_OF_HOST_MEMORY),
                "{entry}"
            );
            assert_eq!(refused.into_spec().width, 1600, "the spec comes back");
            let destroyed = watch.of("vulkan.vkDestroyImage").entered;
            assert_eq!(destroyed, made, "{entry}: images destroyed");
            assert_eq!(
                (device.allocations(), device.counts()),
                (0, counts),
                "{entry}: no memory and no count left"
            );
        }
        watch.reset();
        drop(Image::new(&device, spec(&[0])).expect("the next one is made"));
        assert_eq!(watch.of("vulkan.vkDestroyImage").entered, 1);
        assert_eq!(watch.of("vulkan.vkFreeMemory").entered, 1);
    }
}
