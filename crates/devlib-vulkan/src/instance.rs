//! The instance, owned and counted: [`Instance`], made at API 1.3 from an [`InstanceSpec`].

use core::ffi::{CStr, c_char};
use core::fmt;
use core::ptr::{self, NonNull};
use core::time::Duration;

use devlib::{Binds, Counted, Creator, Undo, Undone};
use worldports::{Call, Clock, World};

use crate::abi;
use crate::catalogue::{Bound, vkCreateInstance};
use crate::error::{CallError, CreateError, DestroyError, Refusal, check};

/// The API version every instance asks for: 1.3, the lowest in which every row is core.
pub(crate) const API_1_3: u32 = (1 << 22) | (3 << 12);

/// The global and instance rows the owners call, resolved by name once per world.
#[devlib::table(library = devlib_vulkan::Vulkan)]
pub(crate) struct InstanceRows {
    vkCreateInstance: _,
    vkDestroyInstance: _,
    vkEnumeratePhysicalDevices: _,
    vkGetPhysicalDeviceProperties2: _,
    vkGetPhysicalDeviceMemoryProperties2: _,
    vkGetPhysicalDeviceQueueFamilyProperties2: _,
    vkGetPhysicalDeviceFeatures2: _,
    vkEnumerateDeviceExtensionProperties: _,
    vkGetPhysicalDeviceExternalBufferProperties: _,
    vkGetPhysicalDeviceExternalSemaphoreProperties: _,
    vkGetPhysicalDeviceFormatProperties2: _,
    vkGetPhysicalDeviceImageFormatProperties2: _,
    vkCreateDevice: _,
}

/// The instance rows as the owners hold them: resolved once per world, bound to it.
pub(crate) type Rows<W> = Bound<W, &'static InstanceRows>;

/// What an instance is made with. The API version is not a field: it is 1.3.
#[derive(Clone, Copy, Debug)]
pub struct InstanceSpec<'a> {
    /// The program's name, as a layer or a driver's profile sees it.
    pub application: &'a CStr,
    /// Instance extensions to enable; none is needed by any owner here. Only the `unsafe`
    /// [`Instance::new_unchecked`] takes a list that is not empty.
    pub extensions: &'a [&'a CStr],
    /// Layers to enable.
    pub layers: &'a [&'a CStr],
}

impl Default for InstanceSpec<'_> {
    fn default() -> Self {
        Self {
            application: c"devlib",
            extensions: &[],
            layers: &[],
        }
    }
}

/// The instance an [`Instance`] counts.
pub(crate) struct Created<W: World> {
    pub(crate) raw: NonNull<abi::VkInstance_T>,
    pub(crate) rows: Rows<W>,
}

// SAFETY: an instance may be used from any thread; `Created` is reached only through its
// `Counted`, which shares it read-only and undoes it once.
unsafe impl<W: World> Send for Created<W> {}
// SAFETY: as above: `&Created` reads its own fields.
unsafe impl<W: World> Sync for Created<W> {}

impl<W: World> Undo for Created<W> {
    const WHAT: &str = "VkInstance";
    type World = W;
    fn world(&self) -> &W {
        self.rows.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the instance was this value's, its last count is going, and every device made
        // from it is gone (each holds a count).
        unsafe {
            self.rows
                .always()
                .vkDestroyInstance(self.raw.as_ptr(), ptr::null())
        };
        Undone::Done
    }
}

/// An instance, owned and counted: destroyed (`vkDestroyInstance`) when its last count is
/// dropped.
///
/// `Clone` adds a count, and every [`PhysicalDevice`](crate::PhysicalDevice) and
/// [`Device`](crate::Device) made from it holds one, so it outlives them. A drop in a process
/// that did not make it (a forked child) calls nothing.
///
/// Keep one for as long as the process uses Vulkan. The loader unloads the driver with the last
/// instance, and NVIDIA's (580) uses up static thread-local space at each load: after about 18
/// loads in one process it can no longer be loaded, and the next instance lists no device of it.
pub struct Instance<W: World> {
    pub(crate) counted: Counted<Created<W>>,
}

impl<W: World> Clone for Instance<W> {
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> Instance<W> {
    /// Makes an instance at API 1.3 (`vkCreateInstance`).
    ///
    /// `lib` is any table of the library that has the creation row; the rows the owners call
    /// are resolved by name in its world once.
    ///
    /// # Errors
    ///
    /// The spec back, with: `Load` where the instance rows cannot be resolved (`NotYet` when
    /// another thread of the world takes more than five seconds to resolve them); the library's refusal (`ERROR_INCOMPATIBLE_DRIVER` from a
    /// loader with no 1.3 driver, `ERROR_LAYER_NOT_PRESENT`). `Unchecked` for a spec that
    /// names extensions, before any call: [`new_unchecked`](Self::new_unchecked) takes them.
    pub fn new<'a, T>(
        lib: &Bound<W, T>,
        spec: InstanceSpec<'a>,
    ) -> Result<Self, CreateError<InstanceSpec<'a>>>
    where
        T: Binds<vkCreateInstance>,
    {
        if !spec.extensions.is_empty() {
            return Err(CreateError::new(
                vkCreateInstance::ENTRY,
                spec,
                Refusal::Unchecked,
            ));
        }
        Self::make(lib, spec)
    }

    /// Makes an instance as [`new`](Self::new) does, with the spec's extensions enabled.
    ///
    /// # Errors
    ///
    /// As [`new`](Self::new)'s, and `ERROR_EXTENSION_NOT_PRESENT`.
    ///
    /// # Safety
    ///
    /// Every extension named is one the loader offers, and every extension it requires is
    /// named too: Vulkan's valid usage, which nothing here can check.
    pub unsafe fn new_unchecked<'a, T>(
        lib: &Bound<W, T>,
        spec: InstanceSpec<'a>,
    ) -> Result<Self, CreateError<InstanceSpec<'a>>>
    where
        T: Binds<vkCreateInstance>,
    {
        Self::make(lib, spec)
    }

    fn make<'a, T>(
        lib: &Bound<W, T>,
        spec: InstanceSpec<'a>,
    ) -> Result<Self, CreateError<InstanceSpec<'a>>>
    where
        T: Binds<vkCreateInstance>,
    {
        let refuse = |spec, why| Err(CreateError::new(vkCreateInstance::ENTRY, spec, why));
        // Another thread of the world may be resolving them: wait for it, as setup may.
        let w = lib.world();
        let deadline = w.clock().now() + Duration::from_secs(5);
        let rows = match InstanceRows::resolve_by(w, deadline) {
            Ok(rows) => rows,
            Err(e) => return refuse(spec, Refusal::Load(Box::new(e))),
        };
        let extensions: Vec<*const c_char> = spec.extensions.iter().map(|e| e.as_ptr()).collect();
        let layers: Vec<*const c_char> = spec.layers.iter().map(|l| l.as_ptr()).collect();
        let application = abi::VkApplicationInfo {
            pApplicationName: spec.application.as_ptr(),
            pEngineName: c"devlib".as_ptr(),
            apiVersion: API_1_3,
            ..abi::VkApplicationInfo::new()
        };
        let info = abi::VkInstanceCreateInfo {
            pApplicationInfo: &raw const application,
            enabledLayerCount: count(&layers),
            ppEnabledLayerNames: layers.as_ptr(),
            enabledExtensionCount: count(&extensions),
            ppEnabledExtensionNames: extensions.as_ptr(),
            ..abi::VkInstanceCreateInfo::new()
        };
        let mut raw: abi::VkInstance = ptr::null_mut();
        // SAFETY: every pointer the structures hold is live for the call (the names are the
        // spec's, borrowed for 'a; the arrays are above); `raw` is valid for the write; the
        // instance is destroyed once, by the undo.
        let answer = unsafe { rows.vkCreateInstance(&raw const info, ptr::null(), &raw mut raw) };
        if let Err(e) = check(vkCreateInstance::ENTRY, answer) {
            return refuse(spec, e.error().clone());
        }
        let Some(raw) = NonNull::new(raw) else {
            return refuse(
                spec,
                Refusal::Vulkan(abi::VkResult::ERROR_INITIALIZATION_FAILED),
            );
        };
        Ok(Self {
            counted: Counted::new(Created { raw, rows }),
        })
    }

    /// The handle as C takes it; never null. Never pass it to `vkDestroyInstance`: the last
    /// count's drop does.
    #[must_use]
    pub fn as_ptr(&self) -> abi::VkInstance {
        self.counted.raw.as_ptr()
    }

    /// How many counts are held, this one included: one per clone, physical device and device.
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

    /// The physical devices, in the loader's order (`vkEnumeratePhysicalDevices`, asked until
    /// the array holds every one).
    ///
    /// # Errors
    ///
    /// The library's refusal; `Forked` in a process that did not make the instance.
    pub fn physical_devices(&self) -> Result<Vec<abi::VkPhysicalDevice>, CallError> {
        use crate::catalogue::vkEnumeratePhysicalDevices as Enumerate;
        if !self.creator().is_current(self.world()) {
            return Err(CallError::new(Enumerate::ENTRY, Refusal::Forked));
        }
        let rows = &self.counted.rows;
        loop {
            let mut n = 0_u32;
            // SAFETY: the instance is live (this count holds it); `n` is valid for the write
            // and a null array asks only the count.
            let answer = unsafe {
                rows.vkEnumeratePhysicalDevices(self.as_ptr(), &raw mut n, ptr::null_mut())
            };
            check(Enumerate::ENTRY, answer)?;
            let mut devices = vec![ptr::null_mut(); n as usize];
            // SAFETY: as above; the array has room for `n` handles, and `n` says so.
            let answer = unsafe {
                rows.vkEnumeratePhysicalDevices(self.as_ptr(), &raw mut n, devices.as_mut_ptr())
            };
            if check(Enumerate::ENTRY, answer)? == abi::VkResult::INCOMPLETE {
                // A device arrived between the two calls: ask again.
                continue;
            }
            devices.truncate(n as usize);
            return Ok(devices);
        }
    }

    /// Ends the instance now, if this is its last count.
    ///
    /// # Errors
    ///
    /// The instance back, with `Shared` while a clone, physical device or device holds a count,
    /// or `Forked` in a process that did not make it (no call is made).
    pub fn destroy(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|created| {
                created.undo();
                Ok(())
            })
            .map_err(|(counted, why)| DestroyError::of(&why, counted, |counted| Self { counted }))
    }

    pub(crate) fn rows(&self) -> &Rows<W> {
        &self.counted.rows
    }
}

/// An array's length as C's `uint32_t` count; an array that long is never built here.
pub(crate) fn count<T>(items: &[T]) -> u32 {
    u32::try_from(items.len()).unwrap_or(u32::MAX)
}

impl<W: World> fmt::Debug for Instance<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Instance")
            .field("raw", &self.as_ptr())
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}
