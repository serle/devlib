//! The library itself: the loader's packed version, and how a device's entries are asked for.
//!
//! Instance- and device-level core commands resolve by name: the loader exports each as a
//! trampoline that dispatches on its first handle, while `vkGetInstanceProcAddr(NULL, …)` gives
//! only the global commands. A device-level table, extension commands included, resolves per
//! `VkDevice` through `vkGetDeviceProcAddr`, itself found by name in the loader.

use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr::NonNull;

use worldports::{LibraryCall, Stateless, World, WorldExt};

use devlib::decl::call::{Ask, failed};
use devlib::decl::read::{Reader, UNREAD};
use devlib::library;
use devlib::{LoadError, Status, Version};

library! {
    /// The Vulkan loader, `libvulkan.so.1`.
    name: Vulkan,
    sonames: ["libvulkan.so.1"],
    version: {
        function: "vkEnumerateInstanceVersion",
        read: Packed,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: minimum,
    resolve: dlsym,
    // a device-level table resolves per `VkDevice`
    resolve_per_device: {
        getter: "vkGetDeviceProcAddr",
        ask: DeviceProcAddr,
        takes_version: false,
        on: device,
        moves_ownership: false,
        fails: never,
    },
    // the version function is new in 1.1: absent, the loader is 1.0
    requires: [{ capability: "vk:instance-version", required: { release: "1.1" } }],
}

/// The release a packed `VK_MAKE_API_VERSION` value stands for: major, minor and patch (the
/// variant, the top three bits, is 0 for Vulkan itself).
pub(crate) fn unpack(v: u32) -> Option<Version> {
    Version::from_parts(&[(v >> 22) & 0x7f, (v >> 12) & 0x3ff, v & 0xfff])
}

/// `VkResult vkEnumerateInstanceVersion(uint32_t*)`, the packed `VK_MAKE_API_VERSION` form.
#[derive(Debug)]
pub enum Packed {}

impl Reader for Packed {
    type Returned = c_int;
    const SHAPE: Version = Version::release("0");

    unsafe fn read<C, W>(w: &W, f: NonNull<c_void>) -> Result<Version, LoadError>
    where
        C: LibraryCall<Handle = (), Returned = c_int, Fails: Stateless>,
        W: World,
    {
        // SAFETY: the caller's contract: `f` is the looked-up definition of the name this reader
        // reads, of this signature, as `Loader`'s `# Safety` promises of every address it answers.
        let f = unsafe {
            core::mem::transmute::<NonNull<c_void>, unsafe extern "C" fn(*mut u32) -> c_int>(f)
        };
        let mut v = 0u32;
        let out = &raw mut v;
        let status = w.call::<C>(()).run(
            // SAFETY: `f` writes one `uint32_t` through its argument, a live local; it is a
            // global command, callable with no instance.
            #[inline(always)]
            || unsafe { f(out) },
        );
        // Anything but VK_SUCCESS.
        failed::<C>(&status)?;
        unpack(v).ok_or(UNREAD)
    }
}

/// `PFN_vkVoidFunction vkGetDeviceProcAddr(VkDevice, const char*)`.
type GetDeviceProcAddr = unsafe extern "C" fn(*mut c_void, *const c_char) -> *const c_void;

/// How `vkGetDeviceProcAddr` is asked: for the device's driver's entry. It takes no version: a
/// device's entries are the ones its creation enabled.
#[derive(Debug)]
pub enum DeviceProcAddr {}

impl Ask for DeviceProcAddr {
    type Handle = *mut c_void;
    type Returned = *const c_void;

    /// `device` is a live `VkDevice` created through the bound copy. Null is an entry the
    /// device does not have (a command of an extension not enabled at creation).
    unsafe fn ask<C, W>(
        w: &W,
        getter: NonNull<c_void>,
        device: *mut c_void,
        name: &CStr,
        _at: Version,
    ) -> Result<Option<NonNull<c_void>>, LoadError>
    where
        C: LibraryCall<Handle = *mut c_void, Returned = *const c_void, Fails: Stateless>,
        W: World,
    {
        // SAFETY: the caller's contract: `getter` is the looked-up definition of
        // `vkGetDeviceProcAddr`, of this signature, as `Loader`'s `# Safety` promises of every
        // address it answers.
        let getter = unsafe { core::mem::transmute::<NonNull<c_void>, GetDeviceProcAddr>(getter) };
        let entry = w.call::<C>(device).run(
            // SAFETY: `device` is live, by the caller's contract, and `name` NUL-terminated.
            #[inline(always)]
            || unsafe { getter(device, name.as_ptr()) },
        );
        Ok(NonNull::new(entry.cast_mut()))
    }
}

/// Binds the Vulkan loader in world `w` and returns what it was found as: its line of a status
/// report.
///
/// The library's own calls while it opens are told to `w`. A program over several families
/// lists them in one report, `devlib::report::<(Vulkan, ..)>(&w)`.
#[must_use]
pub fn status(w: &impl World) -> Status {
    devlib::status::<Vulkan>(w)
}

#[cfg(test)]
mod tests {
    use super::unpack;
    use devlib::Version;

    #[test]
    fn a_packed_api_version_unpacks_to_its_release() {
        // VK_MAKE_API_VERSION(0, 1, 4, 341)
        assert_eq!(
            unpack((1 << 22) | (4 << 12) | 341),
            Some(Version::release("1.4.341"))
        );
        assert_eq!(unpack(1 << 22), Some(Version::release("1.0.0")));
    }
}
