//! Memory Vulkan made, seen by another process while the writing goes on: host-visible memory
//! the writer's processor fills, and device-local memory its queue fills, each exported as an
//! opaque descriptor and imported by a second process on the device of the same UUIDs.

#![cfg(feature = "test_hw")]

mod common;
#[path = "common/gpu.rs"]
mod gpu;

use core::sync::atomic::{AtomicU32, Ordering};
use core::time::Duration;
use std::os::fd::OwnedFd;
use std::time::Instant;

use devlib::test_util::{Pictures, absent, watched_by, watching};
use devlib_vulkan::{
    BufferUse, Device, Exports, Memory, MemorySpec, OpaqueImport, Properties, abi,
};
use gpu::Gpu;
use worldports::{IntoOwnedFd, MemfdFlags, OpaqueFd, Os, World};
use worldports_host::Host;

const SIZE: u64 = 2 << 20;
const WORDS: usize = 1 << 19;
const OPAQUE: abi::VkExternalMemoryHandleTypeFlags =
    abi::VkExternalMemoryHandleTypeFlags::OPAQUE_FD_BIT;

/// What memory the processor reads and writes has.
fn seen_by_host() -> Properties {
    Properties::HOST_VISIBLE | Properties::HOST_COHERENT
}

fn nvidia() -> Option<Device<Host>> {
    let instance = common::instance()?;
    let index = common::nvidia_index(&instance)?;
    Some(common::device(&instance, index))
}

fn memory(device: &Device<Host>, size: u64, wanted: Properties, exports: Exports) -> Memory<Host> {
    let asked = BufferUse {
        size,
        exports,
        ..BufferUse::storage()
    };
    let types = device
        .buffer_requirements(&asked)
        .expect("requirements")
        .memory_types;
    let spec = MemorySpec {
        size,
        memory_type: device
            .physical()
            .facts()
            .memory_types
            .first(types, wanted)
            .expect("a type"),
        exports,
        mapped: wanted.contains(Properties::HOST_VISIBLE),
    };
    Memory::new(device, spec).expect("memory")
}

/// The UUIDs, the memory's type and its length: what a watcher must be told.
fn facts(memory: &Memory<Host>) -> String {
    let of = memory.device().physical().facts();
    let (device, driver) = (of.device_uuid, of.driver_uuid);
    format!(
        "{device:?} {driver:?} {} {}",
        memory.memory_type(),
        memory.len()
    )
}

#[test]
fn another_process_sees_the_writing_go_on() {
    let Some(device) = nvidia() else {
        return absent("the A1000");
    };
    let export = |memory: &Memory<Host>| -> OwnedFd {
        let fd = memory.export_opaque_fd().expect("exported");
        fd.into_owned_fd().expect("a real descriptor")
    };

    let host = memory(&device, SIZE, seen_by_host(), Exports::OPAQUE_FD);
    let at = host.mapped().expect("mapped").cast::<u32>();
    watched_by("the_watcher", export(&host), &facts(&host), |picture| {
        // SAFETY: the mapping holds `WORDS` words, aligned to a page; the other process only
        // reads them, and this one makes no other reference to them.
        let words = unsafe { core::slice::from_raw_parts(at.as_ptr().cast::<AtomicU32>(), WORDS) };
        for word in words {
            word.store(picture, Ordering::Relaxed);
        }
    });

    let gpu = Gpu::new(device.clone());
    let local = memory(&device, SIZE, Properties::DEVICE_LOCAL, Exports::OPAQUE_FD);
    let buffer = gpu.buffer(&local, SIZE, OPAQUE, abi::VkSharingMode::EXCLUSIVE);
    watched_by("the_watcher", export(&local), &facts(&local), |picture| {
        let cmd = gpu.begin();
        gpu.fill(cmd, buffer, 0, SIZE, picture);
        gpu.submit(cmd, &[], &[]);
        gpu.idle();
    });
}

#[test]
fn the_watcher() {
    let Some((fd, told)) = watching() else {
        return;
    };
    let device = nvidia().expect("as in the writer");
    let fd = OpaqueFd::new(Host.os().adopt_fd(fd).expect("adopted"));
    let (rest, size) = told.rsplit_once(' ').expect("a length last");
    let (_, memory_type) = rest.rsplit_once(' ').expect("a type before it");
    let spec = OpaqueImport {
        fd,
        size: size.parse().expect("a length"),
        memory_type: memory_type.parse().expect("a type"),
    };
    // SAFETY: the writer's export; the size and type are the ones it told, and the GPU is
    // compared just below, before anything uses the memory.
    let shared = unsafe { Memory::import_opaque_fd(&device, spec) }.expect("imported");
    assert_eq!(facts(&shared), told, "the writer's GPU, type and length");
    assert_eq!(shared.len(), SIZE);

    // The copy goes to memory of this process's own, which its processor reads.
    let out = memory(
        &device,
        SIZE,
        seen_by_host() | Properties::HOST_CACHED,
        Exports::empty(),
    );
    let gpu = Gpu::new(device);
    let from = gpu.buffer(&shared, SIZE, OPAQUE, abi::VkSharingMode::EXCLUSIVE);
    let none = abi::VkExternalMemoryHandleTypeFlags::empty();
    let into = gpu.buffer(&out, SIZE, none, abi::VkSharingMode::EXCLUSIVE);
    let at = out.mapped().expect("mapped").cast::<u32>();
    let mut seen = Pictures::default();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !seen.enough() {
        assert!(
            Instant::now() < deadline,
            "the writer stood still: {} pictures",
            seen.fresh
        );
        let cmd = gpu.begin();
        gpu.copy(cmd, from, into, SIZE);
        gpu.to_host(cmd, into);
        gpu.submit(cmd, &[], &[]);
        gpu.idle();
        // SAFETY: the mapping holds `WORDS` words, and the queue is idle: nothing writes them.
        seen.look(unsafe { core::slice::from_raw_parts(at.as_ptr(), WORDS) });
    }
    println!(
        "watched: {} fresh pictures of {told}, {} torn",
        seen.fresh, seen.torn
    );
}

#[test]
fn a_watcher_that_is_refused_does_not_hurt_the_writer() {
    let Some(device) = nvidia() else {
        return absent("the A1000");
    };
    let shared = memory(&device, SIZE, seen_by_host(), Exports::OPAQUE_FD);
    let fd = shared.export_opaque_fd().expect("exported");
    let fd = fd.into_owned_fd().expect("a real descriptor");
    let gpu = Gpu::new(device.clone());
    watched_by("the_refused_watcher", fd, &facts(&shared), |picture| {
        let fresh = memory(&device, SIZE, seen_by_host(), Exports::empty());
        let none = abi::VkExternalMemoryHandleTypeFlags::empty();
        let buffer = gpu.buffer(&fresh, SIZE, none, abi::VkSharingMode::EXCLUSIVE);
        let cmd = gpu.begin();
        gpu.fill(cmd, buffer, 0, SIZE, picture);
        gpu.to_host(cmd, buffer);
        gpu.submit(cmd, &[], &[]);
        gpu.idle();
        let at = fresh.mapped().expect("mapped").cast::<u32>();
        // SAFETY: the mapping holds the word, and the queue is idle.
        assert_eq!(unsafe { at.read() }, picture);
    });
}

/// In a process of its own: what it does here may spoil the driver's later allocations.
#[test]
fn the_refused_watcher() {
    let Some((fd, told)) = watching() else {
        return;
    };
    let device = nvidia().expect("as in the writer");
    // Made first: an allocation after a refusal may fail.
    let other = memory(&device, SIZE, seen_by_host(), Exports::DMA_BUF);
    let memory_type = told.split(' ').nth(2).expect("a type");
    let import = |fd: OpaqueFd<_>, size| {
        let spec = OpaqueImport {
            fd,
            size,
            memory_type: memory_type.parse().expect("a type"),
        };
        // SAFETY: wrong on purpose; nothing is bound to the import and nothing reads or writes
        // it: only the driver's answer is looked at.
        unsafe { Memory::import_opaque_fd(&device, spec) }.map(drop)
    };
    let given = || {
        let twin = fd.try_clone().expect("a duplicate");
        OpaqueFd::new(Host.os().adopt_fd(twin).expect("adopted"))
    };
    for size in [SIZE + 4096, SIZE * 2, 1 << 30] {
        assert!(
            import(given(), size).is_err(),
            "{SIZE} bytes told as {size}"
        );
    }
    assert!(import(given(), SIZE / 2).is_ok(), "a part of it is taken");
    let memfd = Host.os().memfd_create(c"no export", MemfdFlags::CLOEXEC);
    assert!(import(OpaqueFd::new(memfd.expect("a memfd")), SIZE).is_err());
    let buf = other.export_dma_buf().expect("exported");
    assert!(import(OpaqueFd::new(buf.into_descriptor()), SIZE).is_err());
}
