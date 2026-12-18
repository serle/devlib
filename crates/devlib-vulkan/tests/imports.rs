//! A failed import gives the descriptor back open, and leaves no number behind: memory and a
//! timeline imported over a refused allocation or import (the observer refuses the call, so
//! the number was given and never taken), then imported for real with what came back. Runs on
//! every device that exports both ways.

mod common;

use std::os::fd::AsRawFd;

use devlib::test_util::{Watch, absent};
use devlib_vulkan::{
    Device, DeviceSpec, DmaBufImport, Exports, Instance, InstanceSpec, Memory, MemorySpec,
    OpaqueImport, PhysicalDevice, Properties, QueueAsk, Refusal, Select, Semaphore, Timeline,
    TimelineSpec, abi, vkAllocateMemory, vkImportSemaphoreFdKHR,
};
use worldports::{Call, DescriptorKind, DmaBuf, LendFd, MemfdFlags, Os, World};
use worldports_host::observed;

#[devlib::table(library = devlib_vulkan::Vulkan)]
struct Setup {
    vkCreateInstance: _,
}

/// How many descriptors the process holds.
fn open() -> usize {
    std::fs::read_dir("/proc/self/fd").expect("procfs").count()
}

/// Whether `fd` is an open descriptor.
fn is_open(fd: &impl LendFd) -> bool {
    let fd = fd.lend_fd().expect("a real descriptor");
    // SAFETY: F_GETFD only reads the descriptor table.
    unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) >= 0 }
}

#[test]
fn a_refused_import_gives_the_descriptor_back_and_leaves_no_number() {
    let watch = Watch::family("vulkan");
    let w = observed! { observer: watch.clone() };
    let Ok(setup) = Setup::resolve(&w) else {
        return absent("the Vulkan loader");
    };
    let Ok(instance) = Instance::new(&setup, InstanceSpec::default()) else {
        return absent("a Vulkan 1.3 instance");
    };
    let n = instance.physical_devices().expect("the list").len();
    let mut ran = 0;
    for i in 0..u32::try_from(n).expect("few") {
        let gpu = PhysicalDevice::select(&instance, Select::Index(i)).expect("listed");
        let extensions = common::offered(&gpu);
        if !(extensions.memory_fd && extensions.dma_buf) {
            continue;
        }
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
        let size = 1 << 16;
        // One allocation per export: no device here reports the two compatible together.
        let exports = Exports::OPAQUE_FD;
        let memory_type = gpu
            .facts()
            .memory_types
            .first(
                device
                    .buffer_requirements(&devlib_vulkan::BufferUse {
                        size,
                        exports,
                        ..devlib_vulkan::BufferUse::storage()
                    })
                    .expect("requirements")
                    .memory_types,
                Properties::empty(),
            )
            .expect("a type");
        let memory = Memory::new(
            &device,
            MemorySpec {
                size,
                memory_type,
                exports,
                mapped: false,
            },
        )
        .expect("exportable memory");
        let shared = Memory::new(
            &device,
            MemorySpec {
                size,
                memory_type,
                exports: Exports::DMA_BUF,
                mapped: false,
            },
        )
        .expect("memory exportable as a dma-buf");

        // Opaque: refused once, then imported with what came back.
        let fd = memory.export_opaque_fd().expect("opaque");
        let before = open();
        watch.refuse_next(vkAllocateMemory::ENTRY, "ERROR_OUT_OF_DEVICE_MEMORY");
        // SAFETY: the device's own export, of `size` bytes, of its type.
        let refused = unsafe {
            Memory::import_opaque_fd(
                &device,
                OpaqueImport {
                    fd,
                    size,
                    memory_type,
                },
            )
        }
        .expect_err("refused");
        assert_eq!(
            refused.error(),
            &Refusal::Vulkan(abi::VkResult::ERROR_OUT_OF_DEVICE_MEMORY)
        );
        let back = refused.into_spec();
        assert!(is_open(&back.fd), "the descriptor came back open");
        assert_eq!(
            open(),
            before,
            "the given number was closed: nothing left behind"
        );
        // SAFETY: as above.
        let imported = unsafe { Memory::import_opaque_fd(&device, back) }.expect("imported");
        // What the driver holds after a success is its own: llvmpipe keeps descriptors of its
        // own for an import, the A1000's driver does not.
        drop(imported);

        // A dma-buf: the same.
        let buf = shared.export_dma_buf().expect("dma-buf");
        let before = open();
        watch.refuse_next(vkAllocateMemory::ENTRY, "ERROR_OUT_OF_DEVICE_MEMORY");
        // SAFETY: the device's own memory, alive while `shared` is; nothing reads it.
        let refused = unsafe {
            Memory::import_dma_buf(
                &device,
                DmaBufImport {
                    buf,
                    wanted: Properties::empty(),
                },
            )
        }
        .expect_err("refused");
        let back = refused.into_spec();
        assert!(is_open(&back.buf), "the dma-buf came back open");
        assert_eq!(back.buf.size(), 1 << 16);
        assert_eq!(open(), before);
        // SAFETY: as above.
        unsafe { Memory::import_dma_buf(&device, back) }.expect("imported");

        // A descriptor declared a dma-buf that is not one, or whose size is not its own, is
        // refused before any call, and comes back open.
        let os = device.world().os();
        let memfd = os
            .memfd_create(c"not-a-dma-buf", MemfdFlags::CLOEXEC)
            .expect("a memfd");
        // SAFETY: refused before the driver sees it.
        let refused = unsafe {
            Memory::import_dma_buf(
                &device,
                DmaBufImport {
                    buf: DmaBuf::from_exported(memfd, 1 << 16),
                    wanted: Properties::empty(),
                },
            )
        }
        .expect_err("refused");
        assert!(
            matches!(
                refused.error(),
                Refusal::WrongKind(DescriptorKind::Memfd { .. })
            ),
            "{:?}",
            refused.error()
        );
        assert!(is_open(&refused.into_spec().buf));
        let buf = shared.export_dma_buf().expect("dma-buf");
        let misdeclared = DmaBuf::from_exported(buf.into_descriptor(), 1 << 12);
        // SAFETY: refused before the driver sees it.
        let refused = unsafe {
            Memory::import_dma_buf(
                &device,
                DmaBufImport {
                    buf: misdeclared,
                    wanted: Properties::empty(),
                },
            )
        }
        .expect_err("refused");
        assert_eq!(refused.error(), &Refusal::WrongSize { actual: 1 << 16 });
        assert!(is_open(&refused.into_spec().buf));

        // A timeline, where offered.
        if gpu.facts().semaphore_exports.timeline_opaque_fd {
            let timeline = Semaphore::<_, Timeline>::new(
                &device,
                TimelineSpec {
                    initial: 5,
                    exportable: true,
                },
            )
            .expect("a timeline");
            let fd = timeline.export_opaque_fd().expect("export");
            let before = open();
            watch.refuse_next(vkImportSemaphoreFdKHR::ENTRY, "ERROR_OUT_OF_HOST_MEMORY");
            // SAFETY: the device's own timeline export.
            let refused = unsafe { Semaphore::import_opaque_fd(&device, fd) }.expect_err("refused");
            let back = refused.into_spec();
            assert!(is_open(&back));
            assert_eq!(open(), before);
            // SAFETY: as above.
            let other = unsafe { Semaphore::import_opaque_fd(&device, back) }.expect("imported");
            assert_eq!(other.value(), Ok(5), "one counter");
        }
        ran += 1;
        println!(
            "imports: {} gave back every refused descriptor",
            gpu.facts().name
        );
    }
    if ran == 0 {
        absent("a device that exports memory both ways");
    }
}
