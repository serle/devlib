//! A logical device, owned and counted: [`Device`], with its own table of commands read
//! through `vkGetDeviceProcAddr`, and its [`Queue`]s, each handed out once.

use core::cell::Cell;
use core::ffi::{CStr, c_char};
use core::fmt;
use core::marker::PhantomData;
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::sync::PoisonError;

use devlib::{Counted, Creator, HandleTable, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{Bound, vkCreateDevice, vkGetDeviceQueue2};
use crate::error::{CallError, CreateError, DestroyError, Refusal};
use crate::instance::count;
use crate::library::Vulkan;
use crate::physical::PhysicalDevice;

/// The device rows the owners call: read for each device through `vkGetDeviceProcAddr`. An
/// extension's row is `None` on a device made without it.
#[devlib::table(library = devlib_vulkan::Vulkan, per_handle(handle = abi::VkDevice))]
pub(crate) struct DeviceRows {
    vkDestroyDevice: _,
    vkDeviceWaitIdle: _,
    vkGetDeviceQueue2: _,
    vkGetDeviceBufferMemoryRequirements: _,
    vkAllocateMemory: _,
    vkFreeMemory: _,
    vkMapMemory: _,
    vkUnmapMemory: _,
    vkCreateImage: _,
    vkDestroyImage: _,
    vkGetImageMemoryRequirements2: _,
    vkBindImageMemory2: _,
    vkGetImageSubresourceLayout: _,
    vkGetImageDrmFormatModifierPropertiesEXT: Option<_>,
    vkCreateSemaphore: _,
    vkDestroySemaphore: _,
    vkSignalSemaphore: _,
    vkWaitSemaphores: _,
    vkGetSemaphoreCounterValue: _,
    vkGetMemoryFdKHR: Option<_>,
    vkGetMemoryFdPropertiesKHR: Option<_>,
    vkGetMemoryHostPointerPropertiesEXT: Option<_>,
    vkGetSemaphoreFdKHR: Option<_>,
    vkImportSemaphoreFdKHR: Option<_>,
}

/// The one row a device whose table could not be read is destroyed through.
#[devlib::table(library = devlib_vulkan::Vulkan, per_handle(handle = abi::VkDevice))]
struct DestroyRow {
    vkDestroyDevice: _,
}

/// Queues of one family a device is made with. Every queue's priority is 1.0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueAsk {
    /// The family's index among the physical device's.
    pub family: u32,
    /// How many of its queues, at least 1.
    pub count: u32,
}

/// The extensions a device is made with: one per extension a row or an owner here needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one switch per extension, as `VkDeviceCreateInfo` takes a list of names"
)]
pub struct Extensions {
    /// `VK_KHR_external_memory_fd`: memory exported and imported as an opaque descriptor.
    pub memory_fd: bool,
    /// `VK_EXT_external_memory_dma_buf`: memory exported and imported as a dma-buf.
    pub dma_buf: bool,
    /// `VK_EXT_external_memory_host`: host pages imported.
    pub host_pointer: bool,
    /// `VK_EXT_image_drm_format_modifier`: images laid out as a format modifier says, which
    /// another device or a compositor can read.
    pub drm_format_modifier: bool,
    /// `VK_KHR_external_semaphore_fd`: semaphores exported and imported.
    pub semaphore_fd: bool,
    /// `VK_KHR_external_fence_fd`: a fence's sync file.
    pub fence_fd: bool,
    /// `VK_EXT_queue_family_foreign`: ranges handed to and from any other device.
    pub queue_family_foreign: bool,
    /// `VK_EXT_memory_budget`: each heap's budget and use.
    pub memory_budget: bool,
}

impl Extensions {
    /// The same, with each extension an enabled one requires: `VK_EXT_external_memory_dma_buf`
    /// requires `VK_KHR_external_memory_fd`. The rest require only core 1.3.
    #[must_use]
    pub fn with_dependencies(self) -> Self {
        Self {
            memory_fd: self.memory_fd || self.dma_buf,
            ..self
        }
    }

    /// Each enabled extension's name.
    pub(crate) fn names(self) -> Vec<&'static CStr> {
        [
            (self.memory_fd, MEMORY_FD),
            (self.dma_buf, DMA_BUF),
            (self.host_pointer, HOST_POINTER),
            (self.drm_format_modifier, DRM_FORMAT_MODIFIER),
            (self.semaphore_fd, SEMAPHORE_FD),
            (self.fence_fd, c"VK_KHR_external_fence_fd"),
            (self.queue_family_foreign, QUEUE_FAMILY_FOREIGN),
            (self.memory_budget, c"VK_EXT_memory_budget"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect()
    }
}

pub(crate) const MEMORY_FD: &CStr = c"VK_KHR_external_memory_fd";
pub(crate) const DMA_BUF: &CStr = c"VK_EXT_external_memory_dma_buf";
pub(crate) const HOST_POINTER: &CStr = c"VK_EXT_external_memory_host";
pub(crate) const DRM_FORMAT_MODIFIER: &CStr = c"VK_EXT_image_drm_format_modifier";
pub(crate) const SEMAPHORE_FD: &CStr = c"VK_KHR_external_semaphore_fd";
pub(crate) const QUEUE_FAMILY_FOREIGN: &CStr = c"VK_EXT_queue_family_foreign";

/// What a device is made with.
#[derive(Clone, Copy, Debug, Default)]
pub struct DeviceSpec<'a> {
    /// The queues, by family.
    pub queues: &'a [QueueAsk],
    /// The extensions the owners here need.
    pub extensions: Extensions,
    /// Any other extensions, by name. Only the `unsafe` [`Device::new_unchecked`] takes a list
    /// that is not empty.
    pub other_extensions: &'a [&'a CStr],
}

/// The device a [`Device`] counts.
pub(crate) struct Made<W: World> {
    pub(crate) raw: NonNull<abi::VkDevice_T>,
    pub(crate) rows: Bound<W, DeviceRows>,
    pub(crate) physical: PhysicalDevice<W>,
    pub(crate) extensions: Extensions,
    queues: Vec<QueueAsk>,
    taken: Mutex<Vec<(u32, u32)>>,
    /// Allocations live on the device, imports included: never above
    /// `maxMemoryAllocationCount`.
    allocations: AtomicU32,
}

// SAFETY: a device may be used from any thread; `Made` is reached only through its `Counted`,
// which shares it read-only (the queues taken sit behind a lock) and undoes it once.
unsafe impl<W: World> Send for Made<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Made<W> {}

impl<W: World> Undo for Made<W> {
    const WHAT: &str = "VkDevice";
    type World = W;
    fn world(&self) -> &W {
        self.rows.world()
    }
    fn undo(&mut self) -> Undone {
        let device = self.raw.as_ptr();
        // SAFETY: the device was this value's and its last count is going: every object made on
        // it is gone (each held a count). Work still running is waited for first, since a
        // destroy under running work is undefined; a lost device answers at once.
        let _ = unsafe { self.rows.always().vkDeviceWaitIdle(device) };
        // SAFETY: as above; the device is idle, or lost.
        unsafe { self.rows.always().vkDestroyDevice(device, ptr::null()) };
        Undone::Done
    }
}

/// A logical device, owned and counted: waited idle and destroyed (`vkDestroyDevice`) when its
/// last count is dropped.
///
/// It holds its own table of commands, read through `vkGetDeviceProcAddr` for its handle, and
/// a count of its instance. `Clone` adds a count, and every [`Memory`](crate::Memory),
/// [`Semaphore`](crate::Semaphore) and [`Queue`] made on it holds one.
pub struct Device<W: World> {
    pub(crate) counted: Counted<Made<W>>,
}

impl<W: World> Device<W> {
    /// Takes one of the device's allocations: false at `maxMemoryAllocationCount`.
    pub(crate) fn take_allocation(&self) -> bool {
        let most = self.physical().facts().max_allocations;
        self.counted
            .allocations
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < most).then_some(n + 1)
            })
            .is_ok()
    }

    /// Gives back an allocation [`take_allocation`](Self::take_allocation) took.
    pub(crate) fn give_back_allocation(&self) {
        self.counted.allocations.fetch_sub(1, Ordering::AcqRel);
    }

    /// How many allocations are live on the device, imports included.
    #[must_use]
    pub fn allocations(&self) -> u32 {
        self.counted.allocations.load(Ordering::Acquire)
    }
}

impl<W: World> Clone for Device<W> {
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> Device<W> {
    /// Makes a device from `physical` (`vkCreateDevice`) with the 1.3 features every owner here
    /// needs (`timelineSemaphore`, `synchronization2`), then reads its table. Each extension is
    /// enabled with those it requires ([`Extensions::with_dependencies`]).
    ///
    /// # Errors
    ///
    /// The spec back, with, before any call: `NoQueue` for no queue, a family asked twice, or a
    /// family or count the physical device lacks; `Unchecked` for other extensions, which
    /// [`new_unchecked`](Self::new_unchecked) takes; `NotOffered` naming the first extension
    /// asked that the physical device does not offer. Then `Forked` in a process that did not
    /// make the instance; the library's refusal; `Load` where the device's table cannot be
    /// read (the device is destroyed).
    pub fn new<'a>(
        physical: &PhysicalDevice<W>,
        spec: DeviceSpec<'a>,
    ) -> Result<Self, CreateError<DeviceSpec<'a>>> {
        if !spec.other_extensions.is_empty() {
            return Err(CreateError::new(
                vkCreateDevice::ENTRY,
                spec,
                Refusal::Unchecked,
            ));
        }
        Self::make(physical, spec)
    }

    /// Makes a device as [`new`](Self::new) does, with the spec's other extensions enabled.
    ///
    /// # Errors
    ///
    /// As [`new`](Self::new)'s.
    ///
    /// # Safety
    ///
    /// Every extension of `other_extensions` is one the device offers, every extension it
    /// requires is enabled too (in the list or in `extensions`), and none needs a feature the
    /// device is not made with: Vulkan's valid usage, which nothing here can check.
    pub unsafe fn new_unchecked<'a>(
        physical: &PhysicalDevice<W>,
        spec: DeviceSpec<'a>,
    ) -> Result<Self, CreateError<DeviceSpec<'a>>> {
        Self::make(physical, spec)
    }

    fn make<'a>(
        physical: &PhysicalDevice<W>,
        spec: DeviceSpec<'a>,
    ) -> Result<Self, CreateError<DeviceSpec<'a>>> {
        let entry = vkCreateDevice::ENTRY;
        let refuse = |spec, why| Err(CreateError::new(entry, spec, why));
        let instance = physical.instance();
        let Some(creator) = Creator::over(instance.world(), [instance.creator()]) else {
            return refuse(spec, Refusal::Forked);
        };
        let families = &physical.facts().queue_families;
        let fits = |ask: &QueueAsk| {
            families
                .get(ask.family as usize)
                .is_some_and(|f| ask.count >= 1 && ask.count <= f.count)
        };
        let repeated = spec
            .queues
            .iter()
            .enumerate()
            .any(|(i, q)| spec.queues[..i].iter().any(|p| p.family == q.family));
        if spec.queues.is_empty() || repeated || !spec.queues.iter().all(fits) {
            return refuse(spec, Refusal::NoQueue);
        }
        let absent = spec
            .extensions
            .with_dependencies()
            .names()
            .into_iter()
            .find(|name| !physical.facts().offers(name));
        if let Some(name) = absent {
            return refuse(spec, Refusal::NotOffered(name));
        }
        let most = spec.queues.iter().map(|q| q.count).max().unwrap_or(1);
        let priorities = vec![1.0_f32; most as usize];
        let queues: Vec<abi::VkDeviceQueueCreateInfo> = spec
            .queues
            .iter()
            .map(|q| abi::VkDeviceQueueCreateInfo {
                queueFamilyIndex: q.family,
                queueCount: q.count,
                pQueuePriorities: priorities.as_ptr(),
                ..abi::VkDeviceQueueCreateInfo::new()
            })
            .collect();
        let names: Vec<*const c_char> = spec
            .extensions
            .with_dependencies()
            .names()
            .into_iter()
            .chain(spec.other_extensions.iter().copied())
            .map(CStr::as_ptr)
            .collect();
        let mut v13 = abi::VkPhysicalDeviceVulkan13Features {
            synchronization2: 1,
            ..abi::VkPhysicalDeviceVulkan13Features::new()
        };
        let v12 = abi::VkPhysicalDeviceVulkan12Features {
            pNext: (&raw mut v13).cast(),
            timelineSemaphore: 1,
            ..abi::VkPhysicalDeviceVulkan12Features::new()
        };
        let info = abi::VkDeviceCreateInfo {
            pNext: (&raw const v12).cast(),
            queueCreateInfoCount: count(&queues),
            pQueueCreateInfos: queues.as_ptr(),
            enabledExtensionCount: count(&names),
            ppEnabledExtensionNames: names.as_ptr(),
            ..abi::VkDeviceCreateInfo::new()
        };
        let mut raw: abi::VkDevice = ptr::null_mut();
        let rows = instance.rows();
        // SAFETY: the physical device is live (its instance count is held); every family and
        // count was checked against its facts; every pointer the structures hold is live for
        // the call; the features asked are core 1.3, which the device is; `raw` is valid for
        // the write; the device is destroyed once, by the undo.
        let answer = unsafe {
            rows.vkCreateDevice(
                physical.as_ptr(),
                &raw const info,
                ptr::null(),
                &raw mut raw,
            )
        };
        if answer.failed() {
            return refuse(spec, Refusal::Vulkan(answer));
        }
        let Some(made) = NonNull::new(raw) else {
            return refuse(
                spec,
                Refusal::Vulkan(abi::VkResult::ERROR_INITIALIZATION_FAILED),
            );
        };
        // SAFETY: the device is live and was made by this library in this world.
        let table = match unsafe { rows.resolve_for::<DeviceRows>(raw) } {
            Ok(table) => table,
            Err(e) => {
                // SAFETY: as above; the device is destroyed once, here, and nothing was made
                // on it.
                if let Ok(destroy) = unsafe { rows.resolve_for::<DestroyRow>(raw) } {
                    // SAFETY: as above.
                    unsafe { destroy.always().vkDestroyDevice(raw, ptr::null()) };
                }
                return refuse(spec, Refusal::Load(Box::new(e)));
            }
        };
        Ok(Self {
            counted: Counted::with_creator(
                Made {
                    raw: made,
                    rows: table,
                    physical: physical.clone(),
                    extensions: spec.extensions.with_dependencies(),
                    queues: spec.queues.to_vec(),
                    taken: Mutex::new(Vec::new()),
                    allocations: AtomicU32::new(0),
                },
                creator,
            ),
        })
    }

    /// The handle as C takes it; never null. Never pass it to `vkDestroyDevice`: the last
    /// count's drop does.
    #[must_use]
    pub fn as_ptr(&self) -> abi::VkDevice {
        self.counted.raw.as_ptr()
    }

    /// The physical device it was made from.
    #[must_use]
    pub fn physical(&self) -> &PhysicalDevice<W> {
        &self.counted.physical
    }

    /// The extensions it was made with.
    #[must_use]
    pub fn extensions(&self) -> Extensions {
        self.counted.extensions
    }

    /// How many counts are held, this one included.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// The process that made it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// The world it was made in.
    #[must_use]
    pub fn world(&self) -> &W {
        self.counted.rows.world()
    }

    /// A table of the device's own commands, read for its handle through
    /// `vkGetDeviceProcAddr`: one world call per entry.
    ///
    /// # Errors
    ///
    /// `Forked` in a process that did not make the device, before any call: every call through
    /// the table would be on the parent's device. `Load`, `NotOffered` naming the first
    /// required entry the device lacks (an extension it was not made with).
    pub fn table<O>(&self) -> Result<Bound<W, O>, CallError>
    where
        O: HandleTable<Library = Vulkan, Handle = abi::VkDevice>,
    {
        let entry = "vulkan.vkGetDeviceProcAddr";
        if !self.counted.creator().is_current(self.world()) {
            return Err(CallError::new(entry, Refusal::Forked));
        }
        // SAFETY: the handle is live while `&self` is, and came from this library in this
        // world.
        unsafe {
            self.physical()
                .instance()
                .rows()
                .resolve_for::<O>(self.as_ptr())
        }
        .map_err(|e| CallError::new(entry, Refusal::Load(Box::new(e))))
    }

    /// Queue `index` of family `family`, handed out once: dropping the [`Queue`] gives it back.
    ///
    /// # Errors
    ///
    /// `NoQueue` for a queue the device was not made with; `QueueTaken` while it is out;
    /// `Forked` in a process that did not make the device.
    pub fn queue(&self, family: u32, index: u32) -> Result<Queue<W>, CallError> {
        let entry = vkGetDeviceQueue2::ENTRY;
        if !self.creator().is_current(self.world()) {
            return Err(CallError::new(entry, Refusal::Forked));
        }
        let made = &*self.counted;
        if !made
            .queues
            .iter()
            .any(|q| q.family == family && index < q.count)
        {
            return Err(CallError::new(entry, Refusal::NoQueue));
        }
        {
            let mut taken = made.taken.lock().unwrap_or_else(PoisonError::into_inner);
            if taken.contains(&(family, index)) {
                return Err(CallError::new(entry, Refusal::QueueTaken));
            }
            taken.push((family, index));
        }
        let info = abi::VkDeviceQueueInfo2 {
            queueFamilyIndex: family,
            queueIndex: index,
            ..abi::VkDeviceQueueInfo2::new()
        };
        let mut raw: abi::VkQueue = ptr::null_mut();
        // SAFETY: the device is live; the family and index were checked against what it was
        // made with; `raw` is valid for the write.
        unsafe {
            made.rows
                .vkGetDeviceQueue2(self.as_ptr(), &raw const info, &raw mut raw);
        }
        Ok(Queue {
            device: self.clone(),
            raw,
            family,
            index,
            not_sync: PhantomData,
        })
    }

    /// Ends the device now, if this is its last count: waits for it idle, then destroys it.
    ///
    /// # Errors
    ///
    /// The device back, with `Shared` while a clone or anything made on it holds a count, or
    /// `Forked` in a process that did not make it (no call is made).
    pub fn destroy(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|made| {
                made.undo();
                Ok(())
            })
            .map_err(|(counted, why)| DestroyError::of(&why, counted, |counted| Self { counted }))
    }

    pub(crate) fn rows(&self) -> &Bound<W, DeviceRows> {
        &self.counted.rows
    }
}

/// A queue of a device, handed out once by [`Device::queue`]; dropping it gives it back.
///
/// Not `Sync` and not `Clone`: a queue's submissions are externally synchronised, and one
/// value per queue keeps that by type. It holds a count of its device.
pub struct Queue<W: World> {
    device: Device<W>,
    raw: abi::VkQueue,
    family: u32,
    index: u32,
    not_sync: PhantomData<Cell<()>>,
}

// SAFETY: a queue may be used from any one thread at a time; `Cell` keeps it from being shared.
unsafe impl<W: World> Send for Queue<W> {}

impl<W: World> Queue<W> {
    /// The handle as C takes it.
    #[must_use]
    pub fn as_ptr(&self) -> abi::VkQueue {
        self.raw
    }

    /// Its family.
    #[must_use]
    pub fn family(&self) -> u32 {
        self.family
    }

    /// Its index in the family.
    #[must_use]
    pub fn index(&self) -> u32 {
        self.index
    }

    /// Its device.
    #[must_use]
    pub fn device(&self) -> &Device<W> {
        &self.device
    }
}

impl<W: World> Drop for Queue<W> {
    fn drop(&mut self) {
        let mut taken = self
            .device
            .counted
            .taken
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        taken.retain(|&q| q != (self.family, self.index));
    }
}

impl<W: World> fmt::Debug for Device<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Device")
            .field("raw", &self.as_ptr())
            .field("name", &self.physical().facts().name)
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}

impl<W: World> fmt::Debug for Queue<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Queue")
            .field("raw", &self.raw)
            .field("family", &self.family)
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}
