//! The `FOREIGN` pair (behind `test_hw`): the A1000 fills host-heap memory, releases it to
//! `FOREIGN` and exports a binary semaphore's sync file; llvmpipe imports the dma-buf and the
//! sync file, acquires the range from `FOREIGN`, and its copy matches.

#![cfg(feature = "test_hw")]

mod common;
#[path = "common/gpu.rs"]
mod gpu;

use core::time::Duration;

use devlib::test_util::absent;
use devlib_vulkan::{
    Binary, BinaryHandle, BinarySpec, BufferRange, BufferUse, DmaBufImport, Exports, Memory,
    MemorySpec, Outside, Properties, Semaphore, Sharing, Timeline, TimelineSpec, Use, abi,
};
use worldports::{Clock, World};
use worldports_host::Host;

const SIZE: u64 = 1 << 21;
const WORD: u32 = 0xf0e1_d2c3;

#[test]
fn the_a1000_hands_a_range_to_llvmpipe_through_foreign() {
    let Some(instance) = common::instance() else {
        return;
    };
    let (Some(a1000), Some(cpu)) = (
        common::nvidia_index(&instance),
        common::llvmpipe_index(&instance),
    ) else {
        return absent("the A1000 and llvmpipe both");
    };
    let (near, far) = (
        common::device(&instance, a1000),
        common::device(&instance, cpu),
    );
    assert!(
        near.extensions().queue_family_foreign,
        "the A1000 offers VK_EXT_queue_family_foreign"
    );
    let dma_buf = abi::VkExternalMemoryHandleTypeFlags::DMA_BUF_BIT_EXT;
    let wanted = BufferUse {
        size: SIZE,
        exports: Exports::DMA_BUF,
        ..BufferUse::storage()
    };
    let host_heap = near
        .physical()
        .facts()
        .memory_types
        .first(
            near.buffer_requirements(&wanted)
                .expect("requirements")
                .memory_types,
            Properties::HOST_VISIBLE | Properties::HOST_COHERENT,
        )
        .expect("a host-visible exportable type");
    assert_eq!(host_heap, 3, "the A1000's host-heap type");
    let shared = Memory::new(
        &near,
        MemorySpec {
            size: SIZE,
            memory_type: host_heap,
            exports: Exports::DMA_BUF,
            mapped: false,
        },
    )
    .expect("shared memory");
    let filled = Semaphore::<_, Binary>::new(
        &near,
        BinarySpec {
            exportable: true,
            only: Some(BinaryHandle::SyncFile),
        },
    )
    .expect("a binary semaphore");

    let near_gpu = gpu::Gpu::new(near.clone());
    let near_buffer = near_gpu.buffer(&shared, SIZE, dma_buf, abi::VkSharingMode::EXCLUSIVE);
    let cmd = near_gpu.begin();
    near_gpu.fill(cmd, near_buffer, 0, SIZE, WORD);
    let range = BufferRange {
        buffer: near_buffer,
        offset: 0,
        size: SIZE,
        sharing: Sharing::Exclusive,
    };
    let wrote = Use {
        stages: abi::VkPipelineStageFlags2::ALL_TRANSFER_BIT,
        access: abi::VkAccessFlags2::TRANSFER_WRITE_BIT,
    };
    let release = near_gpu
        .queue
        .release(range, Outside::Foreign, wrote)
        .expect("release");
    assert_eq!(release.dstQueueFamilyIndex, !2);
    near_gpu.barrier(cmd, &[release]);
    near_gpu.submit(cmd, &[], &[(filled.as_ptr(), 0)]);
    // SAFETY: the signal of `filled` was submitted just now.
    let file = unsafe { filled.export_sync_file() }
        .expect("an export")
        .expect("the A1000 answers a sync file for a submitted signal");

    // llvmpipe: the dma-buf, the sync file, the acquire, a copy to its own host memory.
    let buf = shared.export_dma_buf().expect("dma-buf");
    // SAFETY: the A1000's memory lives while `shared` does (to the end of the test); the A1000
    // writes it only before the sync file signals, and nothing writes it after.
    let imported = unsafe {
        Memory::import_dma_buf(
            &far,
            DmaBufImport {
                buf,
                wanted: Properties::empty(),
            },
        )
    }
    .expect("llvmpipe imports the A1000's dma-buf");
    let gate =
        Semaphore::<_, Binary>::new(&far, BinarySpec::default()).expect("a binary semaphore");
    // SAFETY: nothing is pending on `gate`.
    unsafe { gate.import_sync_file(file) }.expect("the sync file, temporarily");
    let out = Memory::new(
        &far,
        MemorySpec {
            size: SIZE,
            memory_type: 0,
            exports: Exports::empty(),
            mapped: true,
        },
    )
    .expect("host memory");
    let done = Semaphore::<_, Timeline>::new(&far, TimelineSpec::default()).expect("a timeline");
    let far_gpu = gpu::Gpu::new(far.clone());
    let far_buffer = far_gpu.buffer(&imported, SIZE, dma_buf, abi::VkSharingMode::EXCLUSIVE);
    let out_buffer = far_gpu.buffer(
        &out,
        SIZE,
        abi::VkExternalMemoryHandleTypeFlags::empty(),
        abi::VkSharingMode::EXCLUSIVE,
    );
    let cmd = far_gpu.begin();
    let range = BufferRange {
        buffer: far_buffer,
        offset: 0,
        size: SIZE,
        sharing: Sharing::Exclusive,
    };
    let read = Use {
        stages: abi::VkPipelineStageFlags2::ALL_TRANSFER_BIT,
        access: abi::VkAccessFlags2::TRANSFER_READ_BIT,
    };
    let acquired = far_gpu.queue.acquire(range, Outside::Foreign, read);
    if far.extensions().queue_family_foreign {
        far_gpu.barrier(cmd, &[acquired.expect("acquire")]);
    } else {
        let refused = acquired.err().map(|e| e.error().clone());
        assert!(
            matches!(refused, Some(devlib_vulkan::Refusal::NotOffered(_))),
            "{refused:?}"
        );
        println!(
            "foreign: llvmpipe does not offer VK_EXT_queue_family_foreign; acquired by the wait alone"
        );
    }
    far_gpu.copy(cmd, far_buffer, out_buffer, SIZE);
    far_gpu.to_host(cmd, out_buffer);
    far_gpu.submit(cmd, &[(gate.as_ptr(), 0)], &[(done.as_ptr(), 1)]);
    let deadline = Host.clock().now() + Duration::from_secs(5);
    assert_eq!(done.wait_by(1, deadline), Ok(Some(())));
    let at = out.mapped().expect("mapped");
    // SAFETY: the copy is complete and visible to the host; nothing writes the memory now.
    let crossed =
        unsafe { common::all_words(at.as_ptr(), usize::try_from(SIZE).expect("small"), WORD) };
    assert!(crossed, "every word the A1000 wrote, read by llvmpipe");
    println!("foreign: the A1000 handed {SIZE} bytes to llvmpipe by dma-buf and sync file");
    drop((far_gpu, near_gpu));
}
