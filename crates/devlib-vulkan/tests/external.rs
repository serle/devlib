//! The `EXTERNAL` pair (behind `test_hw`): two devices on the A1000 share device-local memory
//! and a timeline by opaque descriptor. The first fills the memory, releases it to
//! `EXTERNAL` and signals; the second waits, acquires it from `EXTERNAL` and copies it to its
//! own host-visible memory; the bytes match.

#![cfg(feature = "test_hw")]

mod common;
#[path = "common/gpu.rs"]
mod gpu;

use core::time::Duration;

use devlib::test_util::absent;
use devlib_vulkan::{
    BufferRange, BufferUse, Exports, Memory, MemorySpec, OpaqueImport, Outside, Properties,
    Semaphore, Sharing, Timeline, TimelineSpec, Use, abi,
};
use worldports::{Clock, World};
use worldports_host::Host;

const SIZE: u64 = 1 << 20;
const WORD: u32 = 0x5eed_f00d;

#[test]
fn two_devices_on_one_gpu_hand_a_range_over_through_external() {
    let Some(instance) = common::instance() else {
        return;
    };
    let Some(index) = common::nvidia_index(&instance) else {
        return absent("the A1000");
    };
    let (near, far) = (
        common::device(&instance, index),
        common::device(&instance, index),
    );
    let opaque = abi::VkExternalMemoryHandleTypeFlags::OPAQUE_FD_BIT;
    let wanted = BufferUse {
        size: SIZE,
        exports: Exports::OPAQUE_FD,
        ..BufferUse::storage()
    };
    let facts = near.physical().facts();
    let shared_type = facts
        .memory_types
        .first(
            near.buffer_requirements(&wanted)
                .expect("requirements")
                .memory_types,
            Properties::DEVICE_LOCAL,
        )
        .expect("a device-local exportable type");
    let shared = Memory::new(
        &near,
        MemorySpec {
            size: SIZE,
            memory_type: shared_type,
            exports: Exports::OPAQUE_FD,
            mapped: false,
        },
    )
    .expect("shared memory");
    let done = Semaphore::<_, Timeline>::new(
        &near,
        TimelineSpec {
            initial: 0,
            exportable: true,
        },
    )
    .expect("a timeline");

    // The far device imports both.
    let fd = shared.export_opaque_fd().expect("export");
    // SAFETY: the near device's export, on the same GPU (same UUIDs), `SIZE` bytes, of its type.
    let imported = unsafe {
        Memory::import_opaque_fd(
            &far,
            OpaqueImport {
                fd,
                size: SIZE,
                memory_type: shared_type,
            },
        )
    }
    .expect("import");
    // SAFETY: the near device's timeline export, on the same GPU.
    let seen =
        unsafe { Semaphore::import_opaque_fd(&far, done.export_opaque_fd().expect("export")) }
            .expect("import");
    let host_type = facts
        .memory_types
        .first(
            far.buffer_requirements(&BufferUse {
                size: SIZE,
                ..BufferUse::storage()
            })
            .expect("requirements")
            .memory_types,
            Properties::HOST_VISIBLE | Properties::HOST_COHERENT,
        )
        .expect("a host-visible type");
    let out = Memory::new(
        &far,
        MemorySpec {
            size: SIZE,
            memory_type: host_type,
            exports: Exports::empty(),
            mapped: true,
        },
    )
    .expect("host memory");
    let far_done =
        Semaphore::<_, Timeline>::new(&far, TimelineSpec::default()).expect("a timeline");

    let (near, far) = (gpu::Gpu::new(near.clone()), gpu::Gpu::new(far.clone()));
    let near_buffer = near.buffer(&shared, SIZE, opaque, abi::VkSharingMode::EXCLUSIVE);
    let far_buffer = far.buffer(&imported, SIZE, opaque, abi::VkSharingMode::EXCLUSIVE);
    let out_buffer = far.buffer(
        &out,
        SIZE,
        abi::VkExternalMemoryHandleTypeFlags::empty(),
        abi::VkSharingMode::EXCLUSIVE,
    );
    let transfer_write = Use {
        stages: abi::VkPipelineStageFlags2::ALL_TRANSFER_BIT,
        access: abi::VkAccessFlags2::TRANSFER_WRITE_BIT,
    };
    let transfer_read = Use {
        stages: abi::VkPipelineStageFlags2::ALL_TRANSFER_BIT,
        access: abi::VkAccessFlags2::TRANSFER_READ_BIT,
    };

    // Near: fill, release to EXTERNAL, signal 1.
    let cmd = near.begin();
    near.fill(cmd, near_buffer, 0, SIZE, WORD);
    let range = BufferRange {
        buffer: near_buffer,
        offset: 0,
        size: SIZE,
        sharing: Sharing::Exclusive,
    };
    let release = near
        .queue
        .release(range, Outside::External, transfer_write)
        .expect("release");
    assert_eq!(
        (release.srcQueueFamilyIndex, release.dstQueueFamilyIndex),
        (0, !1)
    );
    near.barrier(cmd, &[release]);
    near.submit(cmd, &[], &[(done.as_ptr(), 1)]);

    // Far: wait for 1, acquire from EXTERNAL, copy out, make it visible to the host, signal 1.
    let cmd = far.begin();
    let range = BufferRange {
        buffer: far_buffer,
        offset: 0,
        size: SIZE,
        sharing: Sharing::Exclusive,
    };
    let acquire = far
        .queue
        .acquire(range, Outside::External, transfer_read)
        .expect("acquire");
    assert_eq!(
        (acquire.srcQueueFamilyIndex, acquire.dstQueueFamilyIndex),
        (!1, 0)
    );
    far.barrier(cmd, &[acquire]);
    far.copy(cmd, far_buffer, out_buffer, SIZE);
    far.to_host(cmd, out_buffer);
    far.submit(cmd, &[(seen.as_ptr(), 1)], &[(far_done.as_ptr(), 1)]);

    let deadline = Host.clock().now() + Duration::from_secs(5);
    assert_eq!(far_done.wait_by(1, deadline), Ok(Some(())));
    assert_eq!(done.value(), Ok(1), "one counter, two devices");
    let at = out.mapped().expect("mapped");
    // SAFETY: the copy is complete and visible to the host; nothing writes the memory now.
    let crossed =
        unsafe { common::all_words(at.as_ptr(), usize::try_from(SIZE).expect("small"), WORD) };
    assert!(crossed, "every word crossed");
    println!(
        "external: {} handed {SIZE} bytes between two devices",
        facts.name
    );
    drop((near, far));
}
