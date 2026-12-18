//! Work on the GPU (behind `test_hw`): a fill and a copy into exportable host-visible memory,
//! signalled on a timeline and read by the host after a wait and the `HOST_READ` barrier, on
//! every device; prints `submit:` with the p50 of submit-and-wait.

#![cfg(feature = "test_hw")]

mod common;
#[path = "common/gpu.rs"]
mod gpu;

use core::time::Duration;
use std::time::Instant;

use devlib_vulkan::{
    BufferUse, Exports, Memory, MemorySpec, Properties, Semaphore, Timeline, TimelineSpec, abi,
};
use worldports::{Clock, World};
use worldports_host::Host;

const SIZE: u64 = 1 << 20;

#[test]
fn a_fill_and_a_copy_reach_the_host_after_the_timeline() {
    let Some(instance) = common::instance() else {
        return;
    };
    for device in common::devices(&instance) {
        let name = common::name(&device).to_owned();
        let exports = if device.extensions().dma_buf {
            Exports::DMA_BUF
        } else {
            Exports::empty()
        };
        let wanted = BufferUse {
            size: 2 * SIZE,
            exports,
            ..BufferUse::storage()
        };
        let types = device
            .buffer_requirements(&wanted)
            .expect("requirements")
            .memory_types;
        let memory_type = device
            .physical()
            .facts()
            .memory_types
            .first(types, Properties::HOST_VISIBLE | Properties::HOST_COHERENT)
            .expect("a host-visible type");
        let memory = Memory::new(
            &device,
            MemorySpec {
                size: 2 * SIZE,
                memory_type,
                exports,
                mapped: true,
            },
        )
        .expect("memory");
        let timeline =
            Semaphore::<_, Timeline>::new(&device, TimelineSpec::default()).expect("a timeline");
        let gpu = gpu::Gpu::new(device);
        let handles = exports.handle_types();
        let buffer = gpu.buffer(&memory, 2 * SIZE, handles, abi::VkSharingMode::EXCLUSIVE);
        let at = memory.mapped().expect("mapped");

        let mut times = Vec::new();
        for round in 1..=50_u64 {
            let word = 0xdead_0000 | u32::try_from(round).expect("few");
            let started = Instant::now();
            let cmd = gpu.begin();
            gpu.fill(cmd, buffer, 0, SIZE, word);
            let ignored = abi::ApiConstants::QUEUE_FAMILY_IGNORED.0;
            gpu.barrier(
                cmd,
                &[abi::VkBufferMemoryBarrier2 {
                    srcStageMask: abi::VkPipelineStageFlags2::ALL_TRANSFER_BIT,
                    srcAccessMask: abi::VkAccessFlags2::TRANSFER_WRITE_BIT,
                    dstStageMask: abi::VkPipelineStageFlags2::ALL_TRANSFER_BIT,
                    dstAccessMask: abi::VkAccessFlags2::TRANSFER_READ_BIT,
                    srcQueueFamilyIndex: ignored,
                    dstQueueFamilyIndex: ignored,
                    buffer,
                    offset: 0,
                    size: SIZE,
                    ..abi::VkBufferMemoryBarrier2::new()
                }],
            );
            let region = abi::VkBufferCopy {
                srcOffset: 0,
                dstOffset: SIZE,
                size: SIZE,
            };
            // SAFETY: recording; the buffer holds both halves.
            unsafe {
                gpu.record
                    .vkCmdCopyBuffer(cmd, buffer, buffer, 1, &raw const region)
            };
            gpu.to_host(cmd, buffer);
            gpu.submit(cmd, &[], &[(timeline.as_ptr(), round)]);
            let deadline = Host.clock().now() + Duration::from_secs(5);
            assert_eq!(
                timeline.wait_by(round, deadline),
                Ok(Some(())),
                "{name}: round {round}"
            );
            times.push(started.elapsed());
            // SAFETY: the work that wrote the memory is complete (the timeline reached its
            // value) and its writes were made visible to the host; nothing writes it now.
            let crossed = unsafe {
                common::all_words(at.as_ptr(), usize::try_from(2 * SIZE).expect("small"), word)
            };
            assert!(crossed, "{name}: round {round}: every word, both halves");
        }
        times.sort();
        println!(
            "submit: {name} p50 {:?} over {} rounds of a 1 MiB fill and copy",
            times[times.len() / 2],
            times.len()
        );
        drop(gpu);
    }
}
