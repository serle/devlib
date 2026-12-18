// Copyright 2015-2026 The Khronos Group Inc.
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Formats, and what a physical device does with each: transcribed from `vk.xml` 1.4.341.

#![expect(
    missing_docs,
    reason = "each field and constant keeps the specification's name, and its meaning is the specification's"
)]

use core::ffi::{c_int, c_void};

use super::*; // the C types of the other groups, by their C names

devlib::abi! {
    /// What a format can be used for.
    #[abi(c = "VkFormatFeatureFlags", flags, prefix = "VK_FORMAT_FEATURE_")]
    #[repr(transparent)]
    pub struct VkFormatFeatureFlags(pub u32);

    impl VkFormatFeatureFlags {
        pub const SAMPLED_IMAGE_BIT: Self = Self(1);
        pub const STORAGE_IMAGE_BIT: Self = Self(2);
        pub const STORAGE_IMAGE_ATOMIC_BIT: Self = Self(4);
        pub const UNIFORM_TEXEL_BUFFER_BIT: Self = Self(8);
        pub const STORAGE_TEXEL_BUFFER_BIT: Self = Self(16);
        pub const STORAGE_TEXEL_BUFFER_ATOMIC_BIT: Self = Self(32);
        pub const VERTEX_BUFFER_BIT: Self = Self(64);
        pub const COLOR_ATTACHMENT_BIT: Self = Self(128);
        pub const COLOR_ATTACHMENT_BLEND_BIT: Self = Self(256);
        pub const DEPTH_STENCIL_ATTACHMENT_BIT: Self = Self(512);
        pub const BLIT_SRC_BIT: Self = Self(1024);
        pub const BLIT_DST_BIT: Self = Self(2048);
        pub const SAMPLED_IMAGE_FILTER_LINEAR_BIT: Self = Self(4096);
        pub const TRANSFER_SRC_BIT: Self = Self(16384);
        pub const TRANSFER_DST_BIT: Self = Self(32768);
        pub const SAMPLED_IMAGE_FILTER_MINMAX_BIT: Self = Self(65536);
        pub const MIDPOINT_CHROMA_SAMPLES_BIT: Self = Self(131072);
        pub const SAMPLED_IMAGE_YCBCR_CONVERSION_LINEAR_FILTER_BIT: Self = Self(262144);
        pub const SAMPLED_IMAGE_YCBCR_CONVERSION_SEPARATE_RECONSTRUCTION_FILTER_BIT: Self = Self(524288);
        pub const SAMPLED_IMAGE_YCBCR_CONVERSION_CHROMA_RECONSTRUCTION_EXPLICIT_BIT: Self = Self(1048576);
        pub const SAMPLED_IMAGE_YCBCR_CONVERSION_CHROMA_RECONSTRUCTION_EXPLICIT_FORCEABLE_BIT: Self = Self(2097152);
        pub const DISJOINT_BIT: Self = Self(4194304);
        pub const COSITED_CHROMA_SAMPLES_BIT: Self = Self(8388608);
    }

    /// A format of texels.
    #[abi(c = "VkFormat", prefix = "VK_FORMAT_")]
    #[repr(transparent)]
    pub struct VkFormat(pub c_int);

    impl VkFormat {
        pub const UNDEFINED: Self = Self(0);
        pub const R8_UNORM: Self = Self(9);
        pub const R8G8B8A8_UNORM: Self = Self(37);
        pub const B8G8R8A8_UNORM: Self = Self(44);
        pub const R32_UINT: Self = Self(98);
        pub const R32_SFLOAT: Self = Self(100);
    }

    /// What a format can be used for, by tiling.
    #[abi(c = "VkFormatProperties")]
    #[repr(C)]
    pub struct VkFormatProperties {
        /// Format features in case of linear tiling.
        pub linearTilingFeatures: VkFormatFeatureFlags,
        /// Format features in case of optimal tiling.
        pub optimalTilingFeatures: VkFormatFeatureFlags,
        /// Format features supported by buffers.
        pub bufferFeatures: VkFormatFeatureFlags,
    }

    /// [`VkFormatProperties`], with a chain of further answers.
    #[abi(c = "VkFormatProperties2")]
    #[repr(C)]
    pub struct VkFormatProperties2 {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub formatProperties: VkFormatProperties,
    }

    /// One format modifier a format has, and what it can be used for.
    #[abi(c = "VkDrmFormatModifierPropertiesEXT")]
    #[repr(C)]
    pub struct VkDrmFormatModifierPropertiesEXT {
        pub drmFormatModifier: u64,
        pub drmFormatModifierPlaneCount: u32,
        pub drmFormatModifierTilingFeatures: VkFormatFeatureFlags,
    }

    /// The format modifiers a format has, chained to [`VkFormatProperties2`].
    #[abi(c = "VkDrmFormatModifierPropertiesListEXT")]
    #[repr(C)]
    pub struct VkDrmFormatModifierPropertiesListEXT {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub drmFormatModifierCount: u32,
        pub pDrmFormatModifierProperties: *mut VkDrmFormatModifierPropertiesEXT,
    }
}

impl VkFormatProperties2 {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkFormatProperties2 { field, ..VkFormatProperties2::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::FORMAT_PROPERTIES_2,
            ..Self::default()
        }
    }
}

impl VkDrmFormatModifierPropertiesListEXT {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkDrmFormatModifierPropertiesListEXT { field, ..VkDrmFormatModifierPropertiesListEXT::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::DRM_FORMAT_MODIFIER_PROPERTIES_LIST_EXT,
            ..Self::default()
        }
    }
}
