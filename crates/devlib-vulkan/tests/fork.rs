//! A forked child makes and calls nothing through its parent's objects: on a real fork, each
//! owner's constructor and each borrowed call is refused `Forked` before any call, and the
//! parent goes on. Where the loader or a device is absent, the test says so and passes.

mod common;

use core::time::Duration;

use devlib::test_util::{Watch, absent};
use devlib_vulkan::{
    Device, DeviceSpec, Exports, Image, ImageSpec, Instance, InstanceSpec, Memory, MemorySpec,
    PhysicalDevice, Properties, QueueAsk, Refusal, Select, Semaphore, Timeline, TimelineSpec, abi,
};
use worldports::{Clock, World};
use worldports_host::observed;

#[devlib::table(library = devlib_vulkan::Vulkan)]
struct Setup {
    vkCreateInstance: _,
}

#[test]
fn a_forked_child_makes_and_calls_nothing_through_inherited_owners() {
    // The fork is made in a process of its own: the harness's thread, this test's and the
    // driver's. The child takes no lock the driver's threads may hold (it calls no library
    // function), and glibc's fork leaves the allocator's locks free in the child.
    if !devlib::test_util::alone("a_forked_child_makes_and_calls_nothing_through_inherited_owners")
    {
        return;
    }
    let watch = Watch::family("vulkan");
    let w = observed! { observer: watch.clone() };
    let Ok(setup) = Setup::resolve(&w) else {
        return absent("the Vulkan loader");
    };
    let Ok(instance) = Instance::new(&setup, InstanceSpec::default()) else {
        return absent("a Vulkan 1.3 instance");
    };
    // The A1000 where there is one: llvmpipe runs a thread per core.
    let n = u32::try_from(instance.physical_devices().expect("the list").len()).expect("few");
    let index = (0..n)
        .find(|&i| {
            PhysicalDevice::select(&instance, Select::Index(i))
                .is_ok_and(|gpu| gpu.facts().name.contains("NVIDIA"))
        })
        .unwrap_or(0);
    let Ok(gpu) = PhysicalDevice::select(&instance, Select::Index(index)) else {
        return absent("a physical device");
    };
    let device = Device::new(
        &gpu,
        DeviceSpec {
            queues: &[QueueAsk {
                family: 0,
                count: 1,
            }],
            extensions: common::offered(&gpu),
            ..DeviceSpec::default()
        },
    )
    .expect("a device");
    let memory_type = 0;
    let spec = MemorySpec {
        size: 4096,
        memory_type,
        exports: Exports::empty(),
        mapped: false,
    };
    let memory = Memory::new(&device, spec).expect("the parent allocates");
    let timeline =
        Semaphore::<_, Timeline>::new(&device, TimelineSpec::default()).expect("a timeline");
    let image_spec = ImageSpec {
        format: abi::VkFormat::B8G8R8A8_UNORM,
        width: 64,
        height: 64,
        usage: abi::VkImageUsageFlags::TRANSFER_DST_BIT,
        modifiers: &[0],
        exports: Exports::empty(),
        wanted: Properties::empty(),
    };
    // `None` where the device has no format modifiers: the child then asks nothing of it.
    let image = Image::new(&device, image_spec).ok();
    let deadline = w.clock().now() + Duration::from_secs(1);
    let calls = watch.all().len();
    println!("fork: {} threads at the fork", devlib::test_util::threads());

    // SAFETY: the child makes refused calls only (no library call; a refused constructor
    // stats the process) and leaves with `_exit`, running no destructor of the parent's.
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0, "fork");
    if pid == 0 {
        let forked = |r: Option<&Refusal>| r == Some(&Refusal::Forked);
        let mut code = 0;
        if !forked(Memory::new(&device, spec).as_ref().err().map(|e| e.error())) {
            code |= 1;
        }
        let made = Semaphore::<_, Timeline>::new(&device, TimelineSpec::default());
        if !forked(made.as_ref().err().map(|e| e.error())) {
            code |= 2;
        }
        if !forked(timeline.value().as_ref().err().map(|e| e.error())) {
            code |= 4;
        }
        if !forked(
            timeline
                .wait_by(1, deadline)
                .as_ref()
                .err()
                .map(|e| e.error()),
        ) {
            code |= 8;
        }
        if !matches!(memory.free(), Err(e) if e.error() == &devlib_vulkan::NotEnded::Forked) {
            code |= 16;
        }
        if let Some(image) = image {
            if !forked(
                Image::new(&device, image_spec)
                    .as_ref()
                    .err()
                    .map(|e| e.error()),
            ) {
                code |= 64;
            }
            if !matches!(image.destroy(), Err(e) if e.error() == &devlib_vulkan::NotEnded::Forked) {
                code |= 128;
            }
        }
        // The watch is the child's copy: no refusal reached the library.
        if watch.all().len() != calls {
            code |= 32;
        }
        // SAFETY: the child ends here, without unwinding into the harness or running the
        // destructors of the parent's owners.
        unsafe { libc::_exit(code) };
    }
    let mut status = 0;
    // SAFETY: `pid` is this process's child.
    assert_eq!(unsafe { libc::waitpid(pid, &raw mut status, 0) }, pid);
    assert!(libc::WIFEXITED(status), "the child exited");
    assert_eq!(
        libc::WEXITSTATUS(status),
        0,
        "bits: 1 memory, 2 semaphore, 4 value, 8 wait, 16 free, 32 a call reached the library, 64 image, 128 destroy"
    );
    assert_eq!(timeline.value(), Ok(0), "the parent still calls");
    memory.free().expect("the parent frees its last count");
}
