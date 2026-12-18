//! Every entry a test may refuse, refused with each of its codes: the function is not called,
//! the code is the answer, and each out argument holds what `refused_writes` says. The rows
//! found by name are refused with no instance; the device's slots over a device the test made,
//! on every physical device. No refused call reaches the library.

mod common;

use core::ptr::{null, null_mut};

use devlib::test_util::{Seen, Watch, absent};
use devlib::{AsCode, Version};
use devlib_vulkan::{
    Device, DeviceSpec, Instance, InstanceSpec, PhysicalDevice, QueueAsk, Select, abi,
};
use worldports::{Call, LibraryCall};
use worldports_host::observed;

/// Every row found by name that lists a failure a test may ask for.
#[devlib::table(library = devlib_vulkan::Vulkan, requires("vk:refusals" = Version::release("1.1")))]
struct Global {
    vkEnumerateInstanceExtensionProperties: _,
    vkCreateInstance: _,
    vkEnumeratePhysicalDevices: _,
    vkEnumerateDeviceExtensionProperties: _,
    vkCreateDevice: _,
    vkGetPhysicalDeviceImageFormatProperties2: _,
}

/// Every slot that lists a failure a test may ask for; the extensions' as `Option<_>`.
#[devlib::table(library = devlib_vulkan::Vulkan, per_handle(handle = abi::VkDevice))]
struct Slots {
    vkDeviceWaitIdle: _,
    vkAllocateMemory: _,
    vkMapMemory: _,
    vkCreateBuffer: _,
    vkBindBufferMemory2: _,
    vkCreateImage: _,
    vkBindImageMemory2: _,
    vkGetImageDrmFormatModifierPropertiesEXT: _,
    vkCreateSemaphore: _,
    vkSignalSemaphore: _,
    vkWaitSemaphores: _,
    vkGetSemaphoreCounterValue: _,
    vkQueueSubmit2: _,
    vkQueueWaitIdle: _,
    vkCreateCommandPool: _,
    vkAllocateCommandBuffers: _,
    vkBeginCommandBuffer: _,
    vkEndCommandBuffer: _,
    vkCreateFence: _,
    vkWaitForFences: _,
    vkGetFenceStatus: _,
    vkResetFences: _,
    vkGetMemoryFdKHR: _,
    vkGetMemoryFdPropertiesKHR: _,
    vkGetMemoryHostPointerPropertiesEXT: _,
    vkGetSemaphoreFdKHR: _,
    vkImportSemaphoreFdKHR: _,
    vkGetFenceFdKHR: _,
}

/// What an out argument holds before a call, so that a store through it shows.
const UNTOUCHED: usize = 0x5a5a_5a5a_5a5a_5a5a;

/// A handle no call is ever given a chance to read.
fn untouched<T>() -> *mut T {
    core::ptr::without_provenance_mut(UNTOUCHED)
}

/// Refuses `$entry` with each of its codes in turn, calling it with `$arg`s, and checks the
/// answer, that the function was never called, and `$left` afterwards. Answers how many codes
/// that was.
macro_rules! refused {
    ($table:expr, $watch:ident, $entry:ident($($arg:expr),*), $left:expr) => {{
        let entry = <devlib_vulkan::$entry as Call>::ENTRY;
        let codes = <devlib_vulkan::$entry as LibraryCall>::CODES;
        assert!(!codes.is_empty(), "{entry} lists a failure to ask for");
        for (name, number) in codes {
            $watch.reset();
            $watch.refuse(entry, name);
            // SAFETY: the observer refuses this call, so the function is never called and no
            // argument is read; the one store a refusal makes is through a live local.
            let answer = unsafe { $table.$entry($($arg),*) };
            assert_eq!(answer, abi::VkResult::from_code(*number), "{entry} refused with {name}");
            assert_eq!(answer.name(), Some(*name), "{entry}");
            assert_eq!($watch.of(entry), Seen::REFUSED, "{entry}: told once, refused, never called");
            assert_eq!($watch.all().len(), 1, "{entry}: nothing else was called");
            assert!($left, "{entry} refused with {name}: what its out argument was left as");
        }
        codes.len()
    }};
}

#[test]
fn every_refusable_entry_refused_answers_its_code_and_leaves_what_refused_writes_says() {
    let watch = Watch::family("vulkan");
    let w = observed! { observer: watch.clone() };
    let Ok(global) = Global::resolve(&w) else {
        return absent("the Vulkan loader");
    };
    let mut refusals = 0;
    let mut count = 7_u32;
    refusals += refused!(
        global,
        watch,
        vkEnumerateInstanceExtensionProperties(null(), &raw mut count, null_mut()),
        count == 7
    );
    let mut instance: abi::VkInstance = untouched();
    refusals += refused!(
        global,
        watch,
        vkCreateInstance(null(), null(), &raw mut instance),
        instance == untouched()
    );
    refusals += refused!(
        global,
        watch,
        vkEnumeratePhysicalDevices(untouched(), &raw mut count, null_mut()),
        count == 7
    );
    refusals += refused!(
        global,
        watch,
        vkEnumerateDeviceExtensionProperties(untouched(), null(), &raw mut count, null_mut()),
        count == 7
    );
    let mut device: abi::VkDevice = untouched();
    refusals += refused!(
        global,
        watch,
        vkCreateDevice(untouched(), null(), null(), &raw mut device),
        device == untouched()
    );
    let mut limits = abi::VkImageFormatProperties2::new();
    refusals += refused!(
        global,
        watch,
        vkGetPhysicalDeviceImageFormatProperties2(untouched(), null(), &raw mut limits),
        limits.imageFormatProperties.maxExtent.width == 0
    );
    assert_eq!(refusals, 24, "the codes of the six rows found by name");

    // The slots, over a real device made in the observed world with every extension a slot
    // here needs.
    watch.reset();
    let Ok(instance) = Instance::new(&global, InstanceSpec::default()) else {
        return absent("a Vulkan 1.3 instance");
    };
    let n = instance.physical_devices().expect("the list").len();
    if n == 0 {
        return absent("a physical device");
    }
    for i in 0..u32::try_from(n).expect("few") {
        let gpu = PhysicalDevice::select(&instance, Select::Index(i)).expect("listed");
        let made = Device::new(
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
        let Ok(slots) = made.table::<Slots>() else {
            println!(
                "skipped: {} lacks one of the extensions the slots need",
                gpu.facts().name
            );
            continue;
        };
        let d = made.as_ptr();
        let mut slot_refusals = 0;
        slot_refusals += refused!(slots, watch, vkDeviceWaitIdle(d), true);
        let mut memory: abi::VkDeviceMemory = untouched();
        slot_refusals += refused!(
            slots,
            watch,
            vkAllocateMemory(d, null(), null(), &raw mut memory),
            memory == untouched()
        );
        let mut at: *mut core::ffi::c_void = untouched();
        slot_refusals += refused!(
            slots,
            watch,
            vkMapMemory(
                d,
                untouched(),
                0,
                4096,
                abi::VkMemoryMapFlags::empty(),
                &raw mut at
            ),
            at == untouched()
        );
        let mut buffer: abi::VkBuffer = untouched();
        slot_refusals += refused!(
            slots,
            watch,
            vkCreateBuffer(d, null(), null(), &raw mut buffer),
            buffer == untouched()
        );
        slot_refusals += refused!(slots, watch, vkBindBufferMemory2(d, 0, null()), true);
        let mut image: abi::VkImage = untouched();
        slot_refusals += refused!(
            slots,
            watch,
            vkCreateImage(d, null(), null(), &raw mut image),
            image == untouched()
        );
        slot_refusals += refused!(slots, watch, vkBindImageMemory2(d, 0, null()), true);
        let mut picked = abi::VkImageDrmFormatModifierPropertiesEXT::new();
        slot_refusals += refused!(
            slots,
            watch,
            vkGetImageDrmFormatModifierPropertiesEXT(d, untouched(), &raw mut picked),
            picked.drmFormatModifier == 0
        );
        let mut semaphore: abi::VkSemaphore = untouched();
        slot_refusals += refused!(
            slots,
            watch,
            vkCreateSemaphore(d, null(), null(), &raw mut semaphore),
            semaphore == untouched()
        );
        slot_refusals += refused!(slots, watch, vkSignalSemaphore(d, null()), true);
        slot_refusals += refused!(slots, watch, vkWaitSemaphores(d, null(), 0), true);
        let mut value = 7_u64;
        slot_refusals += refused!(
            slots,
            watch,
            vkGetSemaphoreCounterValue(d, untouched(), &raw mut value),
            value == 7
        );
        slot_refusals += refused!(
            slots,
            watch,
            vkQueueSubmit2(untouched(), 0, null(), null_mut()),
            true
        );
        slot_refusals += refused!(slots, watch, vkQueueWaitIdle(untouched()), true);
        let mut pool: abi::VkCommandPool = untouched();
        slot_refusals += refused!(
            slots,
            watch,
            vkCreateCommandPool(d, null(), null(), &raw mut pool),
            pool == untouched()
        );
        let mut commands: abi::VkCommandBuffer = untouched();
        slot_refusals += refused!(
            slots,
            watch,
            vkAllocateCommandBuffers(d, null(), &raw mut commands),
            commands.is_null()
        );
        slot_refusals += refused!(
            slots,
            watch,
            vkBeginCommandBuffer(untouched(), null()),
            true
        );
        slot_refusals += refused!(slots, watch, vkEndCommandBuffer(untouched()), true);
        let mut fence: abi::VkFence = untouched();
        slot_refusals += refused!(
            slots,
            watch,
            vkCreateFence(d, null(), null(), &raw mut fence),
            fence == untouched()
        );
        slot_refusals += refused!(slots, watch, vkWaitForFences(d, 0, null(), 1, 0), true);
        slot_refusals += refused!(slots, watch, vkGetFenceStatus(d, untouched()), true);
        slot_refusals += refused!(slots, watch, vkResetFences(d, 0, null()), true);
        let mut fd = -77;
        slot_refusals += refused!(
            slots,
            watch,
            vkGetMemoryFdKHR(d, null(), &raw mut fd),
            fd == -77
        );
        let mut fd_props = abi::VkMemoryFdPropertiesKHR::new();
        slot_refusals += refused!(
            slots,
            watch,
            vkGetMemoryFdPropertiesKHR(
                d,
                abi::VkExternalMemoryHandleTypeFlags::DMA_BUF_BIT_EXT,
                -1,
                &raw mut fd_props
            ),
            fd_props.memoryTypeBits == 0
        );
        let mut host_props = abi::VkMemoryHostPointerPropertiesEXT::new();
        slot_refusals += refused!(
            slots,
            watch,
            vkGetMemoryHostPointerPropertiesEXT(
                d,
                abi::VkExternalMemoryHandleTypeFlags::HOST_ALLOCATION_BIT_EXT,
                null(),
                &raw mut host_props
            ),
            host_props.memoryTypeBits == 0
        );
        slot_refusals += refused!(
            slots,
            watch,
            vkGetSemaphoreFdKHR(d, null(), &raw mut fd),
            fd == -77
        );
        slot_refusals += refused!(slots, watch, vkImportSemaphoreFdKHR(d, null()), true);
        slot_refusals += refused!(
            slots,
            watch,
            vkGetFenceFdKHR(d, null(), &raw mut fd),
            fd == -77
        );
        assert_eq!(slot_refusals, 54, "the codes of the 28 refusable slots");
        assert_eq!(
            refusals + slot_refusals,
            78,
            "every refusable code of the catalogue"
        );
        println!("refusals: {} answered all 78", gpu.facts().name);
    }
}

/// A call that hands the caller something to give back can never be made and then reported
/// as failed: its row must say so.
#[test]
fn every_row_that_makes_a_handle_or_a_descriptor_moves_ownership() {
    const MADE: &[&str] = &[
        "*mut VkInstance",
        "*mut VkDevice",
        "*mut VkDeviceMemory",
        "*mut VkBuffer",
        "*mut VkImage",
        "*mut VkSemaphore",
        "*mut VkFence",
        "*mut VkCommandPool",
        "*mut VkCommandBuffer",
        "*mut c_int",
        "*mut *mut c_void",
    ];
    let makers: Vec<_> = devlib_vulkan::Vulkan::PROTOTYPES
        .iter()
        .filter(|row| row.args.iter().any(|arg| MADE.contains(arg)))
        .collect();
    for row in &makers {
        assert!(
            row.moves_ownership,
            "{} makes something to give back",
            row.name
        );
    }
    assert_eq!(
        makers.len(),
        13,
        "the rows that make a handle, a descriptor or a mapping"
    );
}

#[test]
fn what_undoes_a_step_cannot_be_refused() {
    let undoes: Vec<_> = devlib_vulkan::Vulkan::PROTOTYPES
        .iter()
        .filter(|row| row.undoes)
        .map(|row| row.name)
        .collect();
    assert_eq!(undoes.len(), 10, "{undoes:?}");
    fn codes<C: LibraryCall>() -> usize {
        C::CODES.len()
    }
    use devlib_vulkan as vk;
    let undo = [
        codes::<vk::vkDestroyInstance>(),
        codes::<vk::vkDestroyDevice>(),
        codes::<vk::vkFreeMemory>(),
        codes::<vk::vkUnmapMemory>(),
        codes::<vk::vkDestroyBuffer>(),
        codes::<vk::vkDestroyImage>(),
        codes::<vk::vkDestroySemaphore>(),
        codes::<vk::vkDestroyCommandPool>(),
        codes::<vk::vkFreeCommandBuffers>(),
        codes::<vk::vkDestroyFence>(),
    ];
    assert_eq!(undo, [0; 10]);
}

/// Every row whose import may or may not close the descriptor after a failure is one whose
/// owner hands it a placed number and settles through `devlib::handover`: `Memory`'s two
/// imports (`vkAllocateMemory`) and `Semaphore`'s two (`vkImportSemaphoreFdKHR`). A new
/// `varies` row is added here with its owner's handover.
#[test]
fn each_row_whose_import_varies_is_settled_through_the_handover() {
    use devlib::abi::Taken;
    let varies: Vec<_> = devlib_vulkan::Vulkan::PROTOTYPES
        .iter()
        .filter(|row| row.takes.is_some_and(|t| t.when == Taken::Varies))
        .map(|row| row.name)
        .collect();
    assert_eq!(varies, ["vkAllocateMemory", "vkImportSemaphoreFdKHR"]);
    let read: Vec<_> = devlib_vulkan::Vulkan::PROTOTYPES
        .iter()
        .filter(|row| row.takes.is_some_and(|t| t.when == Taken::Never))
        .map(|row| row.name)
        .collect();
    assert_eq!(read, ["vkGetMemoryFdPropertiesKHR"], "read, never taken");
}
