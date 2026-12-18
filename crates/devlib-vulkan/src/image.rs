//! Images another device or a compositor can read: [`Image`], made with a list of DRM format
//! modifiers of which the driver picks one, in memory of its own that can be exported.
//!
//! A DRM format modifier is a number that names how an image's texels are arranged in memory:
//! 0 is plain rows, and each other is one of a vendor's tiled forms. A side that imports the
//! image needs the same number, with each plane's offset and pitch ([`Plane`]).

use core::fmt;
use core::ptr::{self, NonNull};

use devlib::{Counted, Creator, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{
    vkBindImageMemory2, vkCreateImage, vkGetImageDrmFormatModifierPropertiesEXT,
    vkGetPhysicalDeviceFormatProperties2, vkGetPhysicalDeviceImageFormatProperties2,
};
use crate::device::{DMA_BUF, DRM_FORMAT_MODIFIER, Device, MEMORY_FD};
use crate::error::{CallError, CreateError, DestroyError, Refusal, check};
use crate::instance::count;
use crate::memory::{Exports, Memory};
use crate::physical::{PhysicalDevice, Properties};

/// One format modifier a device has for a format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormatModifier {
    /// The modifier, as `drm_fourcc.h` numbers it; 0 is linear.
    pub modifier: u64,
    /// How many memory planes an image with it has.
    pub planes: u32,
    /// What such an image can be used for.
    pub features: abi::VkFormatFeatureFlags,
}

/// Where one memory plane of an image lies in its memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plane {
    /// Its first byte.
    pub offset: u64,
    /// The bytes from one row to the next; for a tiled modifier, as the modifier defines it.
    pub pitch: u64,
}

/// What an image is made with: two dimensions, one level, one layer, one sample, owned by one
/// queue family at a time.
#[derive(Clone, Copy, Debug)]
pub struct ImageSpec<'a> {
    /// Its texels' format, one of Vulkan 1.0's.
    pub format: abi::VkFormat,
    /// Its width in texels.
    pub width: u32,
    /// Its height in texels.
    pub height: u32,
    /// What it is used for.
    pub usage: abi::VkImageUsageFlags,
    /// The modifiers the other side takes. The driver picks one, not the list's first: those the
    /// device cannot make such an image with are left out.
    pub modifiers: &'a [u64],
    /// The exports its memory may give.
    pub exports: Exports,
    /// The properties its memory's type must have.
    pub wanted: Properties,
}

impl<W: World> PhysicalDevice<W> {
    /// The format modifiers the device has for `format`, in the driver's order
    /// (`vkGetPhysicalDeviceFormatProperties2`): empty where it has none.
    ///
    /// # Errors
    ///
    /// Before any call: `UnknownFormat` for a format past Vulkan 1.0's; `NotOffered` where the
    /// device does not offer `VK_EXT_image_drm_format_modifier`; `Forked`.
    pub fn format_modifiers(&self, format: abi::VkFormat) -> Result<Vec<FormatModifier>, Refusal> {
        known_format(format)?;
        if !self.facts().offers(DRM_FORMAT_MODIFIER) {
            return Err(Refusal::NotOffered(DRM_FORMAT_MODIFIER));
        }
        let instance = self.instance();
        if !instance.creator().is_current(instance.world()) {
            return Err(Refusal::Forked);
        }
        let mut list = abi::VkDrmFormatModifierPropertiesListEXT::new();
        let ask = |list: &mut abi::VkDrmFormatModifierPropertiesListEXT| {
            let mut properties = abi::VkFormatProperties2 {
                pNext: ptr::from_mut(list).cast(),
                ..abi::VkFormatProperties2::new()
            };
            // SAFETY: the physical device is live (its instance count is held) and offers the
            // extension the chained list is of; the list's array is null, or has room for the
            // count beside it.
            unsafe {
                instance.rows().vkGetPhysicalDeviceFormatProperties2(
                    self.as_ptr(),
                    format,
                    &raw mut properties,
                );
            }
        };
        ask(&mut list);
        let room = list.drmFormatModifierCount as usize;
        let mut found = vec![abi::VkDrmFormatModifierPropertiesEXT::default(); room];
        list.pDrmFormatModifierProperties = found.as_mut_ptr();
        ask(&mut list);
        found.truncate(list.drmFormatModifierCount as usize);
        Ok(found
            .into_iter()
            .map(|m| FormatModifier {
                modifier: m.drmFormatModifier,
                planes: m.drmFormatModifierPlaneCount,
                features: m.drmFormatModifierTilingFeatures,
            })
            .collect())
    }
}

impl<W: World> Device<W> {
    /// The modifiers of `spec`'s list the device has for the format, can make such an image with,
    /// and can export as asked (`vkGetPhysicalDeviceImageFormatProperties2`, for each modifier and export): in the
    /// list's order, never empty.
    ///
    /// # Errors
    ///
    /// Before any call: `Empty` for a width or height of zero, no usage, or an empty list;
    /// `UnknownUsage` for a usage past Vulkan 1.3's featureless core; `UnknownFormat` for a
    /// format past Vulkan 1.0's; `NotEnabled` for a device made without
    /// `VK_EXT_image_drm_format_modifier`, or without an export's extension; `Forked`. Then
    /// `NotExportable` where some modifier suits the image but none can be exported as asked;
    /// `NoModifier` where none suits it; the library's refusal.
    pub fn image_modifiers(&self, spec: &ImageSpec<'_>) -> Result<Vec<u64>, Refusal> {
        if spec.width == 0 || spec.height == 0 || spec.usage.0 == 0 || spec.modifiers.is_empty() {
            return Err(Refusal::Empty);
        }
        if spec.usage.0 & !KNOWN_USAGE != 0 {
            return Err(Refusal::UnknownUsage(spec.usage.0 & !KNOWN_USAGE));
        }
        known_format(spec.format)?;
        let ext = self.extensions();
        if !ext.drm_format_modifier {
            return Err(Refusal::NotEnabled(DRM_FORMAT_MODIFIER));
        }
        if spec.exports.contains(Exports::OPAQUE_FD) && !ext.memory_fd {
            return Err(Refusal::NotEnabled(MEMORY_FD));
        }
        if spec.exports.contains(Exports::DMA_BUF) && !ext.dma_buf {
            return Err(Refusal::NotEnabled(DMA_BUF));
        }
        if !self.creator().is_current(self.world()) {
            return Err(Refusal::Forked);
        }
        let listed = self.physical().format_modifiers(spec.format)?;
        let mut suits = Vec::with_capacity(spec.modifiers.len());
        let mut why = Refusal::NoModifier;
        for &modifier in spec.modifiers {
            // llvmpipe answers yes to a modifier it does not list.
            if !listed.iter().any(|m| m.modifier == modifier) {
                continue;
            }
            match self.suits(spec, modifier)? {
                Suits::Yes => suits.push(modifier),
                Suits::NotExported => why = Refusal::NotExportable,
                Suits::No => {}
            }
        }
        if suits.is_empty() {
            return Err(why);
        }
        Ok(suits)
    }

    /// Whether the device makes `spec`'s image with `modifier`, and exports it as asked.
    fn suits(&self, spec: &ImageSpec<'_>, modifier: u64) -> Result<Suits, Refusal> {
        let fits = |most: abi::VkExtent3D| spec.width <= most.width && spec.height <= most.height;
        let none = abi::VkExternalMemoryHandleTypeFlags::empty();
        match self.image_properties(spec, modifier, none)? {
            Some((most, _)) if fits(most) => {}
            _ => return Ok(Suits::No),
        }
        let asked = spec.exports.handle_types();
        for export in [Exports::OPAQUE_FD, Exports::DMA_BUF] {
            if !spec.exports.contains(export) {
                continue;
            }
            let answer = self.image_properties(spec, modifier, export.handle_types())?;
            let offered = answer.is_some_and(|(most, external)| {
                fits(most)
                    && external
                        .externalMemoryFeatures
                        .contains(abi::VkExternalMemoryFeatureFlags::EXPORTABLE_BIT)
                    && external.compatibleHandleTypes.contains(asked)
            });
            if !offered {
                return Ok(Suits::NotExported);
            }
        }
        Ok(Suits::Yes)
    }

    /// The largest such image with `modifier`, and what its memory as `handle` can do; `None`
    /// where there is no such image.
    fn image_properties(
        &self,
        spec: &ImageSpec<'_>,
        modifier: u64,
        handle: abi::VkExternalMemoryHandleTypeFlags,
    ) -> Result<Option<(abi::VkExtent3D, abi::VkExternalMemoryProperties)>, Refusal> {
        let tiled = abi::VkPhysicalDeviceImageDrmFormatModifierInfoEXT {
            drmFormatModifier: modifier,
            sharingMode: abi::VkSharingMode::EXCLUSIVE,
            ..abi::VkPhysicalDeviceImageDrmFormatModifierInfoEXT::new()
        };
        let external = abi::VkPhysicalDeviceExternalImageFormatInfo {
            pNext: (&raw const tiled).cast(),
            handleType: handle,
            ..abi::VkPhysicalDeviceExternalImageFormatInfo::new()
        };
        // Chained only to ask about a handle: the A1000 answered "no such image" to the two
        // external structures with a handle type of none.
        let exporting = handle != abi::VkExternalMemoryHandleTypeFlags::empty();
        let info = abi::VkPhysicalDeviceImageFormatInfo2 {
            pNext: if exporting {
                (&raw const external).cast()
            } else {
                (&raw const tiled).cast()
            },
            format: spec.format,
            r#type: abi::VK_IMAGE_TYPE_2D,
            tiling: abi::VkImageTiling::DRM_FORMAT_MODIFIER_EXT,
            usage: spec.usage,
            ..abi::VkPhysicalDeviceImageFormatInfo2::new()
        };
        let mut exported = abi::VkExternalImageFormatProperties::new();
        let mut limits = abi::VkImageFormatProperties2 {
            pNext: if exporting {
                (&raw mut exported).cast()
            } else {
                ptr::null_mut()
            },
            ..abi::VkImageFormatProperties2::new()
        };
        let physical = self.physical();
        // SAFETY: the physical device is live (its instance count is held) and offers the
        // extension the modifier's structure is of; the others are core 1.1's; the structures are live for the call.
        let code = unsafe {
            physical
                .instance()
                .rows()
                .vkGetPhysicalDeviceImageFormatProperties2(
                    physical.as_ptr(),
                    &raw const info,
                    &raw mut limits,
                )
        };
        if code == abi::VkResult::ERROR_FORMAT_NOT_SUPPORTED {
            return Ok(None);
        }
        check(vkGetPhysicalDeviceImageFormatProperties2::ENTRY, code)?;
        Ok(Some((
            limits.imageFormatProperties.maxExtent,
            exported.externalMemoryProperties,
        )))
    }
}

/// What a device says of one image with one modifier.
enum Suits {
    /// It makes it, and exports it as asked.
    Yes,
    /// It makes it, but does not export it as asked.
    NotExported,
    /// It makes none.
    No,
}

/// The image an [`Image`] counts. Its undo destroys the image; the memory's count goes after.
struct Made<W: World> {
    raw: NonNull<abi::VkImage_T>,
    memory: Memory<W>,
    format: abi::VkFormat,
    width: u32,
    height: u32,
    modifier: u64,
    planes: Vec<Plane>,
}

// SAFETY: an image may be used from any thread; `Made` is reached only through its `Counted`,
// which shares it read-only and undoes it once.
unsafe impl<W: World> Send for Made<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Made<W> {}

impl<W: World> Undo for Made<W> {
    const WHAT: &str = "VkImage";
    type World = W;
    fn world(&self) -> &W {
        self.memory.device().world()
    }
    fn undo(&mut self) -> Undone {
        let device = self.memory.device();
        // SAFETY: the image was this value's and its last count is going; its device is live
        // (its memory holds a count).
        unsafe {
            device
                .rows()
                .always()
                .vkDestroyImage(device.as_ptr(), self.raw.as_ptr(), ptr::null());
        }
        Undone::Done
    }
}

/// An image and the memory it alone is bound to, owned and counted: destroyed
/// (`vkDestroyImage`) when its last count is dropped, and its memory freed with the memory's
/// own last count.
///
/// Its contents and its layout are undefined until work writes them, in a submission the
/// caller records.
///
/// ```ignore
/// let image = Image::new(&device, ImageSpec {
///     format: abi::VkFormat::B8G8R8A8_UNORM,
///     width: 1600,
///     height: 900,
///     usage: abi::VkImageUsageFlags::TRANSFER_DST_BIT,
///     modifiers: &offered_by_the_compositor,
///     exports: Exports::DMA_BUF,
///     wanted: Properties::DEVICE_LOCAL,
/// })?;
/// let shared = image.memory().export_dma_buf()?;
/// tell(&shared, image.modifier(), image.planes());
/// ```
pub struct Image<W: World> {
    counted: Counted<Made<W>>,
}

impl<W: World> Clone for Image<W> {
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> Image<W> {
    /// Makes an image with one of the spec's modifiers that suit it (`vkCreateImage`), allocates
    /// memory for it alone, with the exports asked, and binds it. The driver picks the modifier:
    /// [`modifier`](Self::modifier) tells which.
    ///
    /// # Errors
    ///
    /// The spec back, with the refusals of [`Device::image_modifiers`]; `NoMemoryType` where no
    /// type the image may use has `wanted`; `TooLarge` and `TooMany` as [`Memory::new`]'s; the
    /// library's refusal. Nothing is left behind.
    pub fn new<'a>(
        device: &Device<W>,
        spec: ImageSpec<'a>,
    ) -> Result<Self, CreateError<ImageSpec<'a>>> {
        Self::make(device, &spec).map_err(|e| CreateError::new(e.entry(), spec, e.error().clone()))
    }

    fn make(device: &Device<W>, spec: &ImageSpec<'_>) -> Result<Self, CallError> {
        let entry = vkCreateImage::ENTRY;
        let refuse = |why| CallError::new(entry, why);
        let Some(creator) = Creator::over(device.world(), [device.creator()]) else {
            return Err(refuse(Refusal::Forked));
        };
        let suits = device.image_modifiers(spec).map_err(refuse)?;
        let list = abi::VkImageDrmFormatModifierListCreateInfoEXT {
            drmFormatModifierCount: count(&suits),
            pDrmFormatModifiers: suits.as_ptr(),
            ..abi::VkImageDrmFormatModifierListCreateInfoEXT::new()
        };
        let external = abi::VkExternalMemoryImageCreateInfo {
            pNext: (&raw const list).cast(),
            handleTypes: spec.exports.handle_types(),
            ..abi::VkExternalMemoryImageCreateInfo::new()
        };
        let info = abi::VkImageCreateInfo {
            pNext: (&raw const external).cast(),
            imageType: abi::VK_IMAGE_TYPE_2D,
            format: spec.format,
            extent: abi::VkExtent3D {
                width: spec.width,
                height: spec.height,
                depth: 1,
            },
            mipLevels: 1,
            arrayLayers: 1,
            samples: abi::VkSampleCountFlags::SAMPLE_COUNT_1_BIT,
            tiling: abi::VkImageTiling::DRM_FORMAT_MODIFIER_EXT,
            usage: spec.usage,
            sharingMode: abi::VkSharingMode::EXCLUSIVE,
            initialLayout: abi::VkImageLayout::UNDEFINED,
            ..abi::VkImageCreateInfo::new()
        };
        let mut raw: abi::VkImage = ptr::null_mut();
        // SAFETY: the device is live and was made with the extensions the chain is of; each
        // modifier of the list was answered to suit the format, size, usage and exports; the
        // structures are live for the call and `raw` valid for the write. The image is destroyed
        // once: below where a later step is refused, else by the undo.
        let code = unsafe {
            device
                .rows()
                .vkCreateImage(device.as_ptr(), &raw const info, ptr::null(), &raw mut raw)
        };
        check(entry, code)?;
        let Some(made) = NonNull::new(raw) else {
            return Err(refuse(Refusal::Vulkan(
                abi::VkResult::ERROR_INITIALIZATION_FAILED,
            )));
        };
        // SAFETY: the image is new, of this device and this spec, and bound to nothing.
        match unsafe { finish(device, spec, made) } {
            Ok(made) => Ok(Self {
                counted: Counted::with_creator(made, creator),
            }),
            Err(e) => {
                // SAFETY: the image was made above, nothing uses it, and it is destroyed once,
                // here.
                unsafe {
                    device
                        .rows()
                        .always()
                        .vkDestroyImage(device.as_ptr(), raw, ptr::null());
                }
                Err(e)
            }
        }
    }

    /// The handle as C takes it; never null. Never pass it to `vkDestroyImage`.
    #[must_use]
    pub fn as_ptr(&self) -> abi::VkImage {
        self.counted.raw.as_ptr()
    }

    /// Its memory, all of it: an export of it is the image's.
    #[must_use]
    pub fn memory(&self) -> &Memory<W> {
        &self.counted.memory
    }

    /// Its device.
    #[must_use]
    pub fn device(&self) -> &Device<W> {
        self.counted.memory.device()
    }

    /// Its texels' format.
    #[must_use]
    pub fn format(&self) -> abi::VkFormat {
        self.counted.format
    }

    /// Its width in texels.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.counted.width
    }

    /// Its height in texels.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.counted.height
    }

    /// The modifier the driver picked from the list.
    #[must_use]
    pub fn modifier(&self) -> u64 {
        self.counted.modifier
    }

    /// Each memory plane's place, one to four of them. Every plane is in the one
    /// [`memory`](Self::memory).
    #[must_use]
    pub fn planes(&self) -> &[Plane] {
        &self.counted.planes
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

    /// Destroys the image now, if this is its last count, and frees its memory unless a clone
    /// of [`memory`](Self::memory) is held.
    ///
    /// # Errors
    ///
    /// The image back, with `Shared` while a clone holds a count, or `Forked` in a process that
    /// did not make it (no call is made).
    pub fn destroy(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|made| {
                made.undo();
                Ok(())
            })
            .map_err(|(counted, why)| DestroyError::of(&why, counted, |counted| Self { counted }))
    }
}

/// Gives a new image its memory, and reads the modifier the driver picked and its planes.
///
/// # Safety
///
/// `raw` is a live image of `device`, made as `spec` says, and bound to no memory. On a failure
/// it is the caller's to destroy.
unsafe fn finish<W: World>(
    device: &Device<W>,
    spec: &ImageSpec<'_>,
    raw: NonNull<abi::VkImage_T>,
) -> Result<Made<W>, CallError> {
    let (rows, image) = (device.rows(), raw.as_ptr());
    // SAFETY: the caller's contract; each export was answered for the image's modifiers.
    let memory = unsafe { Memory::for_image(device, image, spec.exports, spec.wanted) }?;
    let bind = abi::VkBindImageMemoryInfo {
        image,
        memory: memory.as_ptr(),
        ..abi::VkBindImageMemoryInfo::new()
    };
    // SAFETY: the image is bound to nothing yet; the memory was allocated for it, whole.
    let code = unsafe { rows.vkBindImageMemory2(device.as_ptr(), 1, &raw const bind) };
    check(vkBindImageMemory2::ENTRY, code)?;

    let entry = vkGetImageDrmFormatModifierPropertiesEXT::ENTRY;
    let Some(picked) = rows.offered::<vkGetImageDrmFormatModifierPropertiesEXT>() else {
        let why = Refusal::NotEnabled(DRM_FORMAT_MODIFIER);
        return Err(CallError::new(entry, why));
    };
    let mut answer = abi::VkImageDrmFormatModifierPropertiesEXT::new();
    // SAFETY: the image is live and was made with a modifier list; `answer` is valid for the
    // write.
    let code = unsafe {
        picked.vkGetImageDrmFormatModifierPropertiesEXT(device.as_ptr(), image, &raw mut answer)
    };
    check(entry, code)?;
    let modifier = answer.drmFormatModifier;
    let planes = device
        .physical()
        .format_modifiers(spec.format)
        .map_err(|why| CallError::new(vkGetPhysicalDeviceFormatProperties2::ENTRY, why))?
        .iter()
        .find(|m| m.modifier == modifier)
        .map_or(0, |m| m.planes);
    let planes = MEMORY_PLANES
        .into_iter()
        .take(planes as usize)
        .map(|aspect| {
            let part = abi::VkImageSubresource {
                aspectMask: aspect,
                ..abi::VkImageSubresource::default()
            };
            let mut at = abi::VkSubresourceLayout::default();
            // SAFETY: the image is live, its tiling is by modifier, and the plane is one its
            // modifier has.
            unsafe {
                rows.vkGetImageSubresourceLayout(
                    device.as_ptr(),
                    image,
                    &raw const part,
                    &raw mut at,
                );
            }
            Plane {
                offset: at.offset,
                pitch: at.rowPitch,
            }
        })
        .collect();
    Ok(Made {
        raw,
        memory,
        format: spec.format,
        width: spec.width,
        height: spec.height,
        modifier,
        planes,
    })
}

impl<W: World> fmt::Debug for Image<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Image")
            .field("raw", &self.as_ptr())
            .field("format", &self.format())
            .field("width", &self.width())
            .field("height", &self.height())
            .field("modifier", &format_args!("{:#x}", self.modifier()))
            .field("planes", &self.planes())
            .finish_non_exhaustive()
    }
}

/// The aspects that name an image's memory planes, in order.
const MEMORY_PLANES: [abi::VkImageAspectFlags; 4] = [
    abi::VkImageAspectFlags::MEMORY_PLANE_0_BIT_EXT,
    abi::VkImageAspectFlags::MEMORY_PLANE_1_BIT_EXT,
    abi::VkImageAspectFlags::MEMORY_PLANE_2_BIT_EXT,
    abi::VkImageAspectFlags::MEMORY_PLANE_3_BIT_EXT,
];

/// The image usage bits of Vulkan 1.3's core that need no feature and go with any other:
/// transfer source and destination, sampled, storage, colour, depth and input attachment.
const KNOWN_USAGE: u32 = 0xbf;

/// Refuses a format that is not one of Vulkan 1.0's: each later one needs a version, an
/// extension or a feature of its own.
fn known_format(format: abi::VkFormat) -> Result<(), Refusal> {
    if (1..=184).contains(&format.0) {
        Ok(())
    } else {
        Err(Refusal::UnknownFormat(format.0))
    }
}
