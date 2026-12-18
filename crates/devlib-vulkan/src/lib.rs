//! Vulkan for devlib: the loader, `libvulkan.so.1` ([`Vulkan`]); 60 commands catalogued from the
//! registry ([`Bound`]); and counted owners of what the commands make: an [`Instance`], the
//! [`PhysicalDevice`] chosen from it, a [`Device`], its [`Memory`], [`Image`]s,
//! [`Semaphore`]s and [`Queue`]s.
//!
//! Global and instance commands resolve by name. A device's commands are read through
//! `vkGetDeviceProcAddr` for that device, as the slots of a table marked
//! `per_handle(handle = abi::VkDevice)`; [`Device::table`] reads one for the device's own handle.
//!
//! # What does not compile
//!
//! A timeline exports no sync file; the method is a binary semaphore's:
//!
//! ```compile_fail,E0599
//! fn f<W: worldports::World>(s: &devlib_vulkan::Semaphore<W, devlib_vulkan::Timeline>) {
//!     let _ = unsafe { s.export_sync_file() };
//! }
//! ```
//!
//! A binary semaphore is signalled by work, not by the host:
//!
//! ```compile_fail,E0599
//! fn f<W: worldports::World>(s: &devlib_vulkan::Semaphore<W, devlib_vulkan::Binary>) {
//!     let _ = unsafe { s.signal(3) };
//! }
//! ```
//!
//! A timeline imports only a descriptor labelled a timeline's; a memory's export is not:
//!
//! ```compile_fail,E0308
//! fn f<W: worldports::ShareFds>(d: &devlib_vulkan::Device<W>, m: &devlib_vulkan::Memory<W>) {
//!     let fd = m.export_opaque_fd().unwrap();
//!     let _ = unsafe { devlib_vulkan::Semaphore::<W, devlib_vulkan::Timeline>::import_opaque_fd(d, fd) };
//! }
//! ```
//!
//! A queue's submissions are externally synchronised: it is not `Sync`, and there is one
//! value per queue:
//!
//! ```compile_fail,E0277
//! fn shared<T: Sync>(_: &T) {}
//! fn f<W: worldports::World>(q: &devlib_vulkan::Queue<W>) { shared(q) }
//! ```
//!
//! ```compile_fail,E0599
//! fn f<W: worldports::World>(q: devlib_vulkan::Queue<W>) { let _ = (q.clone(), q); }
//! ```
//!
//! Every handle is a pointer to its own opaque type, so one handle does not go where another
//! does:
//!
//! ```compile_fail,E0308
//! fn f(memory: devlib_vulkan::abi::VkDeviceMemory) -> devlib_vulkan::abi::VkBuffer { memory }
//! ```
//!
//! # Platform
//!
//! x86-64 Linux only: every handle is a pointer there, and the structures are laid out as that
//! target's C compiler lays them out. Building for another target is a compile error, until the
//! layouts are checked there.

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!(
    "devlib-vulkan speaks the Vulkan loader's ABI as x86-64 Linux lays it out: another target needs its own layouts checked first"
);

// The crate's own tables name the library and its entries as a consumer does.
extern crate self as devlib_vulkan;

pub mod abi;
mod barrier;
mod catalogue;
pub mod codes;
mod device;
mod error;
mod handover;
mod image;
mod instance;
mod library;
mod memory;
mod physical;
mod semaphore;

pub use barrier::{BufferRange, Outside, Sharing, Use};
pub use catalogue::{
    Always, Bound, Labelled, vkAllocateCommandBuffers, vkAllocateMemory, vkBeginCommandBuffer,
    vkBindBufferMemory2, vkBindImageMemory2, vkCmdCopyBuffer, vkCmdCopyBufferToImage,
    vkCmdCopyImageToBuffer, vkCmdFillBuffer, vkCmdPipelineBarrier2, vkCreateBuffer,
    vkCreateCommandPool, vkCreateDevice, vkCreateFence, vkCreateImage, vkCreateInstance,
    vkCreateSemaphore, vkDestroyBuffer, vkDestroyCommandPool, vkDestroyDevice, vkDestroyFence,
    vkDestroyImage, vkDestroyInstance, vkDestroySemaphore, vkDeviceWaitIdle, vkEndCommandBuffer,
    vkEnumerateDeviceExtensionProperties, vkEnumerateInstanceExtensionProperties,
    vkEnumeratePhysicalDevices, vkFreeCommandBuffers, vkFreeMemory,
    vkGetDeviceBufferMemoryRequirements, vkGetDeviceQueue2, vkGetFenceFdKHR, vkGetFenceStatus,
    vkGetImageDrmFormatModifierPropertiesEXT, vkGetImageMemoryRequirements2,
    vkGetImageSubresourceLayout, vkGetMemoryFdKHR, vkGetMemoryFdPropertiesKHR,
    vkGetMemoryHostPointerPropertiesEXT, vkGetPhysicalDeviceExternalBufferProperties,
    vkGetPhysicalDeviceExternalSemaphoreProperties, vkGetPhysicalDeviceFeatures2,
    vkGetPhysicalDeviceFormatProperties2, vkGetPhysicalDeviceImageFormatProperties2,
    vkGetPhysicalDeviceMemoryProperties2, vkGetPhysicalDeviceProperties2,
    vkGetPhysicalDeviceQueueFamilyProperties2, vkGetSemaphoreCounterValue, vkGetSemaphoreFdKHR,
    vkImportSemaphoreFdKHR, vkMapMemory, vkQueueSubmit2, vkQueueWaitIdle, vkResetFences,
    vkSignalSemaphore, vkUnmapMemory, vkWaitForFences, vkWaitSemaphores,
};
pub use device::{Device, DeviceSpec, Extensions, Queue, QueueAsk};
pub use error::{CallError, CreateError, DestroyError, ImportError, NotEnded, Refusal};
pub use image::{FormatModifier, Image, ImageSpec, Plane};
pub use instance::{Instance, InstanceSpec};
pub use library::{DeviceProcAddr, Vulkan, status};
pub use memory::{
    BufferUse, Caching, DmaBufImport, Exports, HostImport, Memory, MemorySpec, OpaqueImport,
    Requirements,
};
pub use physical::{
    Facts, Heap, MemoryType, MemoryTypes, PhysicalDevice, Properties, QueueFamily, Select,
    SemaphoreExports, Uuid,
};
pub use semaphore::{
    Binary, BinaryHandle, BinarySpec, Semaphore, SemaphoreType, Timeline, TimelineSpec,
};
