//! Pixels through a tiled image on the GPU (behind `test_hw`): a buffer copied into an image of
//! the modifier the driver picks, and back into another buffer, texel for texel; prints
//! `image copy:` with the p50 of submit-and-wait for the first copy alone.

#![cfg(feature = "test_hw")]

mod common;
#[path = "common/gpu.rs"]
mod gpu;

use core::time::Duration;
use std::time::Instant;

use devlib_vulkan::{
    BufferUse, Exports, Image, ImageSpec, Memory, MemorySpec, Properties, Semaphore, Timeline,
    TimelineSpec, abi,
};
use gpu::Gpu;
use worldports::{Clock, World};
use worldports_host::Host;

const BGRA: abi::VkFormat = abi::VkFormat::B8G8R8A8_UNORM;
const WIDTH: u32 = 2400;
const HEIGHT: u32 = 1350;
/// One image's texels, packed.
const BYTES: u64 = WIDTH as u64 * HEIGHT as u64 * 4;

#[test]
fn texels_copied_into_a_tiled_image_come_back_the_same() {
    let Some(instance) = common::instance() else {
        return;
    };
    for device in common::devices(&instance) {
        let name = common::name(&device).to_owned();
        let Ok(listed) = device.physical().format_modifiers(BGRA) else {
            continue;
        };
        let modifiers: Vec<u64> = listed.iter().map(|m| m.modifier).collect();
        let spec = ImageSpec {
            format: BGRA,
            width: WIDTH,
            height: HEIGHT,
            usage: abi::VkImageUsageFlags::TRANSFER_DST_BIT
                | abi::VkImageUsageFlags::TRANSFER_SRC_BIT,
            modifiers: &modifiers,
            exports: Exports::DMA_BUF,
            wanted: Properties::DEVICE_LOCAL,
        };
        let image = Image::new(&device, spec).unwrap_or_else(|e| panic!("{name}: {e}"));

        // The texels sent lie in the first half of the buffer, those read back in the second.
        let wanted = BufferUse {
            size: 2 * BYTES,
            ..BufferUse::storage()
        };
        let types = device
            .buffer_requirements(&wanted)
            .expect("requirements")
            .memory_types;
        let visible = Properties::HOST_VISIBLE | Properties::HOST_COHERENT;
        let memory_type = device
            .physical()
            .facts()
            .memory_types
            .first(types, visible | Properties::HOST_CACHED)
            .expect("a cached host-visible type");
        let spec = MemorySpec {
            size: 2 * BYTES,
            memory_type,
            exports: Exports::empty(),
            mapped: true,
        };
        let memory = Memory::new(&device, spec).expect("memory");
        let timeline =
            Semaphore::<_, Timeline>::new(&device, TimelineSpec::default()).expect("a timeline");
        let gpu = Gpu::new(device);
        let buffer = gpu.buffer(
            &memory,
            2 * BYTES,
            abi::VkExternalMemoryHandleTypeFlags::empty(),
            abi::VkSharingMode::EXCLUSIVE,
        );
        let texels = usize::try_from(BYTES / 4).expect("small");
        let at = memory.mapped().expect("mapped").cast::<u32>();
        // SAFETY: the mapping holds `2 * texels` words, aligned to a page, and no work runs on
        // the device yet.
        let words = unsafe { core::slice::from_raw_parts_mut(at.as_ptr(), 2 * texels) };
        for (i, word) in words.iter_mut().enumerate() {
            let i = u32::try_from(i).expect("small");
            *word = i.wrapping_mul(0x9e37_79b9);
        }

        let none = (abi::VkImageLayout::UNDEFINED, abi::VkAccessFlags2::NONE);
        let written = (
            abi::VkImageLayout::TRANSFER_DST_OPTIMAL,
            abi::VkAccessFlags2::TRANSFER_WRITE_BIT,
        );
        let read = (
            abi::VkImageLayout::TRANSFER_SRC_OPTIMAL,
            abi::VkAccessFlags2::TRANSFER_READ_BIT,
        );
        let mut times = Vec::new();
        let rounds = 50_u64;
        for round in 1..=rounds {
            let started = Instant::now();
            let cmd = gpu.begin();
            gpu.lay_out(cmd, &image, none, written);
            let region = Gpu::whole(&image, 0);
            // SAFETY: recording; the buffer holds the image's texels from the offset on, and the
            // image is in the layout named.
            unsafe {
                gpu.record.vkCmdCopyBufferToImage(
                    cmd,
                    buffer,
                    image.as_ptr(),
                    written.0,
                    1,
                    &raw const region,
                );
            }
            if round == rounds {
                gpu.lay_out(cmd, &image, written, read);
                let region = Gpu::whole(&image, BYTES);
                // SAFETY: as above, the other way.
                unsafe {
                    gpu.record.vkCmdCopyImageToBuffer(
                        cmd,
                        image.as_ptr(),
                        read.0,
                        buffer,
                        1,
                        &raw const region,
                    );
                }
                gpu.to_host(cmd, buffer);
            }
            gpu.submit(cmd, &[], &[(timeline.as_ptr(), round)]);
            let deadline = Host.clock().now() + Duration::from_secs(5);
            assert_eq!(timeline.wait_by(round, deadline), Ok(Some(())), "{name}");
            if round < rounds {
                times.push(started.elapsed());
            }
        }
        // SAFETY: the work is complete and its writes were made visible to the host; nothing
        // writes the memory now.
        let words = unsafe { core::slice::from_raw_parts(at.as_ptr(), 2 * texels) };
        assert!(
            words[..texels] == words[texels..],
            "{name}: every texel came back through modifier {:#x}",
            image.modifier()
        );
        times.sort();
        println!(
            "image copy: {name} {WIDTH}x{HEIGHT} into {:#x}, p50 {:?} from host memory",
            image.modifier(),
            times[times.len() / 2]
        );
        drop(gpu);
    }
}
