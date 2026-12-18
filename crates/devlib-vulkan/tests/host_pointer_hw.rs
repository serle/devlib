//! The GPU writes imported memfd pages (behind `test_hw`): on every device that imports host
//! pages, a fill through a buffer over the import, and the CPU reads every byte right after
//! the timeline and the `HOST_READ` barrier.

#![cfg(feature = "test_hw")]

mod common;
#[path = "common/gpu.rs"]
mod gpu;

use core::ptr::NonNull;
use core::time::Duration;

use devlib_vulkan::{Caching, HostImport, Memory, Semaphore, Timeline, TimelineSpec, abi};
use worldports::{Clock, World};
use worldports_host::Host;

const SIZE: usize = 1 << 21;

/// `SIZE` bytes of a new memfd, mapped shared; the descriptor is closed and the mapping
/// keeps the file.
fn memfd_pages() -> NonNull<u8> {
    // SAFETY: a new descriptor, closed once below.
    let fd = unsafe { libc::memfd_create(c"host_pointer_hw".as_ptr(), libc::MFD_CLOEXEC) };
    assert!(fd >= 0, "memfd_create");
    assert_eq!(
        // SAFETY: `fd` is the new memfd.
        unsafe { libc::ftruncate(fd, i64::try_from(SIZE).expect("small")) },
        0
    );
    // SAFETY: a fresh shared mapping of the whole file.
    let at = unsafe {
        libc::mmap(
            core::ptr::null_mut(),
            SIZE,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd,
            0,
        )
    };
    // SAFETY: `fd` is this function's; the mapping keeps the file.
    unsafe { libc::close(fd) };
    assert_ne!(at, libc::MAP_FAILED);
    NonNull::new(at.cast::<u8>()).expect("mapped")
}

#[test]
fn the_gpu_writes_memfd_pages_the_cpu_then_reads() {
    let Some(instance) = common::instance() else {
        return;
    };
    for device in common::devices(&instance) {
        let name = common::name(&device).to_owned();
        if !device.extensions().host_pointer {
            continue;
        }
        let pages = memfd_pages();
        // SAFETY: memfd pages, mapped until the munmap below, after the memory is freed.
        let memory = unsafe {
            Memory::import_host(
                &device,
                HostImport {
                    address: pages,
                    len: SIZE as u64,
                },
            )
        }
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(memory.caching(), Caching::Cached);
        let done =
            Semaphore::<_, Timeline>::new(&device, TimelineSpec::default()).expect("a timeline");
        let gpu = gpu::Gpu::new(device);
        let host = abi::VkExternalMemoryHandleTypeFlags::HOST_ALLOCATION_BIT_EXT;
        let buffer = gpu.buffer(&memory, SIZE as u64, host, abi::VkSharingMode::EXCLUSIVE);
        let cmd = gpu.begin();
        gpu.fill(cmd, buffer, 0, SIZE as u64, 0x1357_9bdf);
        gpu.to_host(cmd, buffer);
        gpu.submit(cmd, &[], &[(done.as_ptr(), 1)]);
        assert_eq!(
            done.wait_by(1, Host.clock().now() + Duration::from_secs(5)),
            Ok(Some(()))
        );
        // SAFETY: the fill is complete and visible to the host; nothing writes the pages now.
        let crossed = unsafe { common::all_words(pages.as_ptr(), SIZE, 0x1357_9bdf) };
        assert!(crossed, "{name}: every byte the GPU wrote");
        println!(
            "host_pointer_hw: {name} wrote {SIZE} bytes of memfd pages at type {}",
            memory.memory_type()
        );
        drop(gpu);
        memory.free().expect("the last count");
        // SAFETY: the mapping is this test's and nothing imports it now.
        unsafe { libc::munmap(pages.as_ptr().cast(), SIZE) };
    }
}
