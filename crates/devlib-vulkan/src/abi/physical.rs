// Copyright 2015-2026 The Khronos Group Inc.
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! A physical device's answers: its properties, limits, memory, queue families and features,
//! transcribed from `vk.xml` 1.4.341.

#![expect(
    missing_docs,
    reason = "each field and constant keeps the specification's name, and its meaning is the specification's"
)]

use core::ffi::{c_char, c_void};

use super::*; // the C types of the other groups, by their C names

devlib::abi! {
    /// A physical device's limits.
    #[abi(c = "VkPhysicalDeviceLimits")]
    #[repr(C)]
    pub struct VkPhysicalDeviceLimits {
        /// Max 1D image dimension.
        pub maxImageDimension1D: u32,
        /// Max 2D image dimension.
        pub maxImageDimension2D: u32,
        /// Max 3D image dimension.
        pub maxImageDimension3D: u32,
        /// Max cube map image dimension.
        pub maxImageDimensionCube: u32,
        /// Max layers for image arrays.
        pub maxImageArrayLayers: u32,
        /// Max texel buffer size (fstexels).
        pub maxTexelBufferElements: u32,
        /// Max uniform buffer range (bytes).
        pub maxUniformBufferRange: u32,
        /// Max storage buffer range (bytes).
        pub maxStorageBufferRange: u32,
        /// Max size of the push constants pool (bytes).
        pub maxPushConstantsSize: u32,
        /// Max number of device memory allocations supported.
        pub maxMemoryAllocationCount: u32,
        /// Max number of samplers that can be allocated on a device.
        pub maxSamplerAllocationCount: u32,
        /// Granularity (in bytes) at which buffers and images can be bound to adjacent memory for simultaneous usage.
        pub bufferImageGranularity: VkDeviceSize,
        /// Total address space available for sparse allocations (bytes).
        pub sparseAddressSpaceSize: VkDeviceSize,
        /// Max number of descriptors sets that can be bound to a pipeline.
        pub maxBoundDescriptorSets: u32,
        /// Max number of samplers allowed per-stage in a descriptor set.
        pub maxPerStageDescriptorSamplers: u32,
        /// Max number of uniform buffers allowed per-stage in a descriptor set.
        pub maxPerStageDescriptorUniformBuffers: u32,
        /// Max number of storage buffers allowed per-stage in a descriptor set.
        pub maxPerStageDescriptorStorageBuffers: u32,
        /// Max number of sampled images allowed per-stage in a descriptor set.
        pub maxPerStageDescriptorSampledImages: u32,
        /// Max number of storage images allowed per-stage in a descriptor set.
        pub maxPerStageDescriptorStorageImages: u32,
        /// Max number of input attachments allowed per-stage in a descriptor set.
        pub maxPerStageDescriptorInputAttachments: u32,
        /// Max number of resources allowed by a single stage.
        pub maxPerStageResources: u32,
        /// Max number of samplers allowed in all stages in a descriptor set.
        pub maxDescriptorSetSamplers: u32,
        /// Max number of uniform buffers allowed in all stages in a descriptor set.
        pub maxDescriptorSetUniformBuffers: u32,
        /// Max number of dynamic uniform buffers allowed in all stages in a descriptor set.
        pub maxDescriptorSetUniformBuffersDynamic: u32,
        /// Max number of storage buffers allowed in all stages in a descriptor set.
        pub maxDescriptorSetStorageBuffers: u32,
        /// Max number of dynamic storage buffers allowed in all stages in a descriptor set.
        pub maxDescriptorSetStorageBuffersDynamic: u32,
        /// Max number of sampled images allowed in all stages in a descriptor set.
        pub maxDescriptorSetSampledImages: u32,
        /// Max number of storage images allowed in all stages in a descriptor set.
        pub maxDescriptorSetStorageImages: u32,
        /// Max number of input attachments allowed in all stages in a descriptor set.
        pub maxDescriptorSetInputAttachments: u32,
        /// Max number of vertex input attribute slots.
        pub maxVertexInputAttributes: u32,
        /// Max number of vertex input binding slots.
        pub maxVertexInputBindings: u32,
        /// Max vertex input attribute offset added to vertex buffer offset.
        pub maxVertexInputAttributeOffset: u32,
        /// Max vertex input binding stride.
        pub maxVertexInputBindingStride: u32,
        /// Max number of output components written by vertex shader.
        pub maxVertexOutputComponents: u32,
        /// Max level supported by tessellation primitive generator.
        pub maxTessellationGenerationLevel: u32,
        /// Max patch size (vertices).
        pub maxTessellationPatchSize: u32,
        /// Max number of input components per-vertex in TCS.
        pub maxTessellationControlPerVertexInputComponents: u32,
        /// Max number of output components per-vertex in TCS.
        pub maxTessellationControlPerVertexOutputComponents: u32,
        /// Max number of output components per-patch in TCS.
        pub maxTessellationControlPerPatchOutputComponents: u32,
        /// Max total number of per-vertex and per-patch output components in TCS.
        pub maxTessellationControlTotalOutputComponents: u32,
        /// Max number of input components per vertex in TES.
        pub maxTessellationEvaluationInputComponents: u32,
        /// Max number of output components per vertex in TES.
        pub maxTessellationEvaluationOutputComponents: u32,
        /// Max invocation count supported in geometry shader.
        pub maxGeometryShaderInvocations: u32,
        /// Max number of input components read in geometry stage.
        pub maxGeometryInputComponents: u32,
        /// Max number of output components written in geometry stage.
        pub maxGeometryOutputComponents: u32,
        /// Max number of vertices that can be emitted in geometry stage.
        pub maxGeometryOutputVertices: u32,
        /// Max total number of components (all vertices) written in geometry stage.
        pub maxGeometryTotalOutputComponents: u32,
        /// Max number of input components read in fragment stage.
        pub maxFragmentInputComponents: u32,
        /// Max number of output attachments written in fragment stage.
        pub maxFragmentOutputAttachments: u32,
        /// Max number of output attachments written when using dual source blending.
        pub maxFragmentDualSrcAttachments: u32,
        /// Max total number of storage buffers, storage images and output buffers.
        pub maxFragmentCombinedOutputResources: u32,
        /// Max total storage size of work group local storage (bytes).
        pub maxComputeSharedMemorySize: u32,
        /// Max num of compute work groups that may be dispatched by a single command (x,y,z).
        pub maxComputeWorkGroupCount: [u32; 3],
        /// Max total compute invocations in a single local work group.
        pub maxComputeWorkGroupInvocations: u32,
        /// Max local size of a compute work group (x,y,z).
        pub maxComputeWorkGroupSize: [u32; 3],
        /// Number bits of subpixel precision in screen x and y.
        pub subPixelPrecisionBits: u32,
        /// Number bits of precision for selecting texel weights.
        pub subTexelPrecisionBits: u32,
        /// Number bits of precision for selecting mipmap weights.
        pub mipmapPrecisionBits: u32,
        /// Max index value for indexed draw calls (for 32-bit indices).
        pub maxDrawIndexedIndexValue: u32,
        /// Max draw count for indirect drawing calls.
        pub maxDrawIndirectCount: u32,
        /// Max absolute sampler LOD bias.
        pub maxSamplerLodBias: f32,
        /// Max degree of sampler anisotropy.
        pub maxSamplerAnisotropy: f32,
        /// Max number of active viewports.
        pub maxViewports: u32,
        /// Max viewport dimensions (x,y).
        pub maxViewportDimensions: [u32; 2],
        /// Viewport bounds range (min,max).
        pub viewportBoundsRange: [f32; 2],
        /// Number bits of subpixel precision for viewport.
        pub viewportSubPixelBits: u32,
        /// Min required alignment of pointers returned by `vkMapMemory` (bytes).
        pub minMemoryMapAlignment: usize,
        /// Min required alignment for texel buffer offsets (bytes).
        pub minTexelBufferOffsetAlignment: VkDeviceSize,
        /// Min required alignment for uniform buffer sizes and offsets (bytes).
        pub minUniformBufferOffsetAlignment: VkDeviceSize,
        /// Min required alignment for storage buffer offsets (bytes).
        pub minStorageBufferOffsetAlignment: VkDeviceSize,
        /// Min texel offset for `OpTextureSampleOffset`.
        pub minTexelOffset: i32,
        /// Max texel offset for `OpTextureSampleOffset`.
        pub maxTexelOffset: u32,
        /// Min texel offset for `OpTextureGatherOffset`.
        pub minTexelGatherOffset: i32,
        /// Max texel offset for `OpTextureGatherOffset`.
        pub maxTexelGatherOffset: u32,
        /// Furthest negative offset for interpolateAtOffset.
        pub minInterpolationOffset: f32,
        /// Furthest positive offset for interpolateAtOffset.
        pub maxInterpolationOffset: f32,
        /// Number of subpixel bits for interpolateAtOffset.
        pub subPixelInterpolationOffsetBits: u32,
        /// Max width for a framebuffer.
        pub maxFramebufferWidth: u32,
        /// Max height for a framebuffer.
        pub maxFramebufferHeight: u32,
        /// Max layer count for a layered framebuffer.
        pub maxFramebufferLayers: u32,
        /// Supported color sample counts for a framebuffer.
        pub framebufferColorSampleCounts: VkSampleCountFlags,
        /// Supported depth sample counts for a framebuffer.
        pub framebufferDepthSampleCounts: VkSampleCountFlags,
        /// Supported stencil sample counts for a framebuffer.
        pub framebufferStencilSampleCounts: VkSampleCountFlags,
        /// Supported sample counts for a subpass which uses no attachments.
        pub framebufferNoAttachmentsSampleCounts: VkSampleCountFlags,
        /// Max number of color attachments per subpass.
        pub maxColorAttachments: u32,
        /// Supported color sample counts for a non-integer sampled image.
        pub sampledImageColorSampleCounts: VkSampleCountFlags,
        /// Supported sample counts for an integer image.
        pub sampledImageIntegerSampleCounts: VkSampleCountFlags,
        /// Supported depth sample counts for a sampled image.
        pub sampledImageDepthSampleCounts: VkSampleCountFlags,
        /// Supported stencil sample counts for a sampled image.
        pub sampledImageStencilSampleCounts: VkSampleCountFlags,
        /// Supported sample counts for a storage image.
        pub storageImageSampleCounts: VkSampleCountFlags,
        /// Max number of sample mask words.
        pub maxSampleMaskWords: u32,
        /// Timestamps on graphics and compute queues.
        pub timestampComputeAndGraphics: VkBool32,
        /// Number of nanoseconds it takes for timestamp query value to increment by 1.
        pub timestampPeriod: f32,
        /// Max number of clip distances.
        pub maxClipDistances: u32,
        /// Max number of cull distances.
        pub maxCullDistances: u32,
        /// Max combined number of user clipping.
        pub maxCombinedClipAndCullDistances: u32,
        /// Distinct queue priorities available.
        pub discreteQueuePriorities: u32,
        /// Range (min,max) of supported point sizes.
        pub pointSizeRange: [f32; 2],
        /// Range (min,max) of supported line widths.
        pub lineWidthRange: [f32; 2],
        /// Granularity of supported point sizes.
        pub pointSizeGranularity: f32,
        /// Granularity of supported line widths.
        pub lineWidthGranularity: f32,
        /// Line rasterization follows preferred rules.
        pub strictLines: VkBool32,
        /// Supports standard sample locations for all supported sample counts.
        pub standardSampleLocations: VkBool32,
        /// Optimal offset of buffer copies.
        pub optimalBufferCopyOffsetAlignment: VkDeviceSize,
        /// Optimal pitch of buffer copies.
        pub optimalBufferCopyRowPitchAlignment: VkDeviceSize,
        /// Minimum size and alignment for non-coherent host-mapped device memory access.
        pub nonCoherentAtomSize: VkDeviceSize,
    }

    /// What a physical device does with sparse resources.
    #[abi(c = "VkPhysicalDeviceSparseProperties")]
    #[repr(C)]
    pub struct VkPhysicalDeviceSparseProperties {
        /// Sparse resources support: GPU will access all 2D (single sample) sparse resources using the standard sparse image block shapes (based on pixel format).
        pub residencyStandard2DBlockShape: VkBool32,
        /// Sparse resources support: GPU will access all 2D (multisample) sparse resources using the standard sparse image block shapes (based on pixel format).
        pub residencyStandard2DMultisampleBlockShape: VkBool32,
        /// Sparse resources support: GPU will access all 3D sparse resources using the standard sparse image block shapes (based on pixel format).
        pub residencyStandard3DBlockShape: VkBool32,
        /// Sparse resources support: Images with mip level dimensions that are NOT a multiple of the sparse image block dimensions will be placed in the mip tail.
        pub residencyAlignedMipSize: VkBool32,
        /// Sparse resources support: GPU can consistently access non-resident regions of a resource, all reads return as if data is 0, writes are discarded.
        pub residencyNonResidentStrict: VkBool32,
    }

    /// A physical device's version, identity and limits.
    #[abi(c = "VkPhysicalDeviceProperties")]
    #[repr(C)]
    pub struct VkPhysicalDeviceProperties {
        pub apiVersion: u32,
        pub driverVersion: u32,
        pub vendorID: u32,
        pub deviceID: u32,
        pub deviceType: VkPhysicalDeviceType,
        pub deviceName: [c_char; 256],
        pub pipelineCacheUUID: [u8; 16],
        pub limits: VkPhysicalDeviceLimits,
        pub sparseProperties: VkPhysicalDeviceSparseProperties,
    }

    /// [`VkPhysicalDeviceProperties`], with a chain of further answers.
    #[abi(c = "VkPhysicalDeviceProperties2")]
    #[repr(C)]
    pub struct VkPhysicalDeviceProperties2 {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub properties: VkPhysicalDeviceProperties,
    }

    /// A physical device's UUIDs: the device's and its driver's.
    #[abi(c = "VkPhysicalDeviceIDProperties")]
    #[repr(C)]
    pub struct VkPhysicalDeviceIDProperties {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub deviceUUID: [u8; 16],
        pub driverUUID: [u8; 16],
        pub deviceLUID: [u8; 8],
        pub deviceNodeMask: u32,
        pub deviceLUIDValid: VkBool32,
    }

    /// The largest allocation and descriptor set a physical device takes.
    #[abi(c = "VkPhysicalDeviceMaintenance3Properties")]
    #[repr(C)]
    pub struct VkPhysicalDeviceMaintenance3Properties {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub maxPerSetDescriptors: u32,
        pub maxMemoryAllocationSize: VkDeviceSize,
    }

    /// The alignment a host pointer import needs.
    #[abi(c = "VkPhysicalDeviceExternalMemoryHostPropertiesEXT")]
    #[repr(C)]
    pub struct VkPhysicalDeviceExternalMemoryHostPropertiesEXT {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub minImportedHostPointerAlignment: VkDeviceSize,
    }

    /// A memory type: its heap and its properties.
    #[abi(c = "VkMemoryType")]
    #[repr(C)]
    pub struct VkMemoryType {
        /// Memory properties of this memory type.
        pub propertyFlags: VkMemoryPropertyFlags,
        /// Index of the memory heap allocations of this memory type are taken from.
        pub heapIndex: u32,
    }

    /// A memory heap: its size and what it is.
    #[abi(c = "VkMemoryHeap")]
    #[repr(C)]
    pub struct VkMemoryHeap {
        /// Available memory in the heap.
        pub size: VkDeviceSize,
        /// Flags for the heap.
        pub flags: VkMemoryHeapFlags,
    }

    /// A physical device's memory types and heaps.
    #[abi(c = "VkPhysicalDeviceMemoryProperties")]
    #[repr(C)]
    pub struct VkPhysicalDeviceMemoryProperties {
        pub memoryTypeCount: u32,
        pub memoryTypes: [VkMemoryType; 32],
        pub memoryHeapCount: u32,
        pub memoryHeaps: [VkMemoryHeap; 16],
    }

    /// [`VkPhysicalDeviceMemoryProperties`], with a chain of further answers.
    #[abi(c = "VkPhysicalDeviceMemoryProperties2")]
    #[repr(C)]
    pub struct VkPhysicalDeviceMemoryProperties2 {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub memoryProperties: VkPhysicalDeviceMemoryProperties,
    }

    /// Each heap's budget and usage for this process.
    #[abi(c = "VkPhysicalDeviceMemoryBudgetPropertiesEXT")]
    #[repr(C)]
    pub struct VkPhysicalDeviceMemoryBudgetPropertiesEXT {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub heapBudget: [VkDeviceSize; 16],
        pub heapUsage: [VkDeviceSize; 16],
    }

    /// A size in three dimensions.
    #[abi(c = "VkExtent3D")]
    #[repr(C)]
    pub struct VkExtent3D {
        pub width: u32,
        pub height: u32,
        pub depth: u32,
    }

    /// A queue family: what its queues do and how many there are.
    #[abi(c = "VkQueueFamilyProperties")]
    #[repr(C)]
    pub struct VkQueueFamilyProperties {
        /// Queue flags.
        pub queueFlags: VkQueueFlags,
        pub queueCount: u32,
        pub timestampValidBits: u32,
        /// Minimum alignment requirement for image transfers.
        pub minImageTransferGranularity: VkExtent3D,
    }

    /// [`VkQueueFamilyProperties`], with a chain of further answers.
    #[abi(c = "VkQueueFamilyProperties2")]
    #[repr(C)]
    pub struct VkQueueFamilyProperties2 {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub queueFamilyProperties: VkQueueFamilyProperties,
    }

    /// The features of Vulkan 1.0 a physical device has.
    #[abi(c = "VkPhysicalDeviceFeatures")]
    #[repr(C)]
    pub struct VkPhysicalDeviceFeatures {
        /// Out of bounds buffer accesses are well defined.
        pub robustBufferAccess: VkBool32,
        /// Full 32-bit range of indices for indexed draw calls.
        pub fullDrawIndexUint32: VkBool32,
        /// Image views which are arrays of cube maps.
        pub imageCubeArray: VkBool32,
        /// Blending operations are controlled per-attachment.
        pub independentBlend: VkBool32,
        /// Geometry stage.
        pub geometryShader: VkBool32,
        /// Tessellation control and evaluation stage.
        pub tessellationShader: VkBool32,
        /// Per-sample shading and interpolation.
        pub sampleRateShading: VkBool32,
        /// Blend operations which take two sources.
        pub dualSrcBlend: VkBool32,
        /// Logic operations.
        pub logicOp: VkBool32,
        /// Multi draw indirect.
        pub multiDrawIndirect: VkBool32,
        /// Indirect drawing can use non-zero firstInstance.
        pub drawIndirectFirstInstance: VkBool32,
        /// Depth clamping.
        pub depthClamp: VkBool32,
        /// Depth bias clamping.
        pub depthBiasClamp: VkBool32,
        /// Point and wireframe fill modes.
        pub fillModeNonSolid: VkBool32,
        /// Depth bounds test.
        pub depthBounds: VkBool32,
        /// Lines with width greater than 1.
        pub wideLines: VkBool32,
        /// Points with size greater than 1.
        pub largePoints: VkBool32,
        /// The fragment alpha component can be forced to maximum representable alpha value.
        pub alphaToOne: VkBool32,
        /// Viewport arrays.
        pub multiViewport: VkBool32,
        /// Anisotropic sampler filtering.
        pub samplerAnisotropy: VkBool32,
        /// ETC texture compression formats.
        pub textureCompressionETC2: VkBool32,
        /// ASTC LDR texture compression formats.
        pub textureCompressionASTC_LDR: VkBool32,
        /// BC1-7 texture compressed formats.
        pub textureCompressionBC: VkBool32,
        /// Precise occlusion queries returning actual sample counts.
        pub occlusionQueryPrecise: VkBool32,
        /// Pipeline statistics query.
        pub pipelineStatisticsQuery: VkBool32,
        /// Stores and atomic ops on storage buffers and images are supported in vertex, tessellation, and geometry stages.
        pub vertexPipelineStoresAndAtomics: VkBool32,
        /// Stores and atomic ops on storage buffers and images are supported in the fragment stage.
        pub fragmentStoresAndAtomics: VkBool32,
        /// Tessellation and geometry stages can export point size.
        pub shaderTessellationAndGeometryPointSize: VkBool32,
        /// Image gather with runtime values and independent offsets.
        pub shaderImageGatherExtended: VkBool32,
        /// The extended set of formats can be used for storage images.
        pub shaderStorageImageExtendedFormats: VkBool32,
        /// Multisample images can be used for storage images.
        pub shaderStorageImageMultisample: VkBool32,
        /// Read from storage image does not require format qualifier.
        pub shaderStorageImageReadWithoutFormat: VkBool32,
        /// Write to storage image does not require format qualifier.
        pub shaderStorageImageWriteWithoutFormat: VkBool32,
        /// Arrays of uniform buffers can be accessed with dynamically uniform indices.
        pub shaderUniformBufferArrayDynamicIndexing: VkBool32,
        /// Arrays of sampled images can be accessed with dynamically uniform indices.
        pub shaderSampledImageArrayDynamicIndexing: VkBool32,
        /// Arrays of storage buffers can be accessed with dynamically uniform indices.
        pub shaderStorageBufferArrayDynamicIndexing: VkBool32,
        /// Arrays of storage images can be accessed with dynamically uniform indices.
        pub shaderStorageImageArrayDynamicIndexing: VkBool32,
        /// Clip distance in shaders.
        pub shaderClipDistance: VkBool32,
        /// Cull distance in shaders.
        pub shaderCullDistance: VkBool32,
        /// 64-bit floats (doubles) in shaders.
        pub shaderFloat64: VkBool32,
        /// 64-bit integers in shaders.
        pub shaderInt64: VkBool32,
        /// 16-bit integers in shaders.
        pub shaderInt16: VkBool32,
        /// Shader can use texture operations that return resource residency information (requires sparseNonResident support).
        pub shaderResourceResidency: VkBool32,
        /// Shader can use texture operations that specify minimum resource LOD.
        pub shaderResourceMinLod: VkBool32,
        /// Sparse resources support: Resource memory can be managed at opaque page level rather than object level.
        pub sparseBinding: VkBool32,
        /// Sparse resources support: GPU can access partially resident buffers.
        pub sparseResidencyBuffer: VkBool32,
        /// Sparse resources support: GPU can access partially resident 2D (non-MSAA non-depth/stencil) images.
        pub sparseResidencyImage2D: VkBool32,
        /// Sparse resources support: GPU can access partially resident 3D images.
        pub sparseResidencyImage3D: VkBool32,
        /// Sparse resources support: GPU can access partially resident MSAA 2D images with 2 samples.
        pub sparseResidency2Samples: VkBool32,
        /// Sparse resources support: GPU can access partially resident MSAA 2D images with 4 samples.
        pub sparseResidency4Samples: VkBool32,
        /// Sparse resources support: GPU can access partially resident MSAA 2D images with 8 samples.
        pub sparseResidency8Samples: VkBool32,
        /// Sparse resources support: GPU can access partially resident MSAA 2D images with 16 samples.
        pub sparseResidency16Samples: VkBool32,
        /// Sparse resources support: GPU can correctly access data aliased into multiple locations (opt-in).
        pub sparseResidencyAliased: VkBool32,
        /// Multisample rate must be the same for all pipelines in a subpass.
        pub variableMultisampleRate: VkBool32,
        /// Queries may be inherited from primary to secondary command buffers.
        pub inheritedQueries: VkBool32,
    }

    /// [`VkPhysicalDeviceFeatures`], with a chain of further features.
    #[abi(c = "VkPhysicalDeviceFeatures2")]
    #[repr(C)]
    pub struct VkPhysicalDeviceFeatures2 {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub features: VkPhysicalDeviceFeatures,
    }

    /// The features of Vulkan 1.2 a physical device has.
    #[abi(c = "VkPhysicalDeviceVulkan12Features")]
    #[repr(C)]
    pub struct VkPhysicalDeviceVulkan12Features {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub samplerMirrorClampToEdge: VkBool32,
        pub drawIndirectCount: VkBool32,
        /// 8-bit integer variables supported in `StorageBuffer`.
        pub storageBuffer8BitAccess: VkBool32,
        /// 8-bit integer variables supported in `StorageBuffer` and `Uniform`.
        pub uniformAndStorageBuffer8BitAccess: VkBool32,
        /// 8-bit integer variables supported in `PushConstant`.
        pub storagePushConstant8: VkBool32,
        pub shaderBufferInt64Atomics: VkBool32,
        pub shaderSharedInt64Atomics: VkBool32,
        /// 16-bit floats (halfs) in shaders.
        pub shaderFloat16: VkBool32,
        /// 8-bit integers in shaders.
        pub shaderInt8: VkBool32,
        pub descriptorIndexing: VkBool32,
        pub shaderInputAttachmentArrayDynamicIndexing: VkBool32,
        pub shaderUniformTexelBufferArrayDynamicIndexing: VkBool32,
        pub shaderStorageTexelBufferArrayDynamicIndexing: VkBool32,
        pub shaderUniformBufferArrayNonUniformIndexing: VkBool32,
        pub shaderSampledImageArrayNonUniformIndexing: VkBool32,
        pub shaderStorageBufferArrayNonUniformIndexing: VkBool32,
        pub shaderStorageImageArrayNonUniformIndexing: VkBool32,
        pub shaderInputAttachmentArrayNonUniformIndexing: VkBool32,
        pub shaderUniformTexelBufferArrayNonUniformIndexing: VkBool32,
        pub shaderStorageTexelBufferArrayNonUniformIndexing: VkBool32,
        pub descriptorBindingUniformBufferUpdateAfterBind: VkBool32,
        pub descriptorBindingSampledImageUpdateAfterBind: VkBool32,
        pub descriptorBindingStorageImageUpdateAfterBind: VkBool32,
        pub descriptorBindingStorageBufferUpdateAfterBind: VkBool32,
        pub descriptorBindingUniformTexelBufferUpdateAfterBind: VkBool32,
        pub descriptorBindingStorageTexelBufferUpdateAfterBind: VkBool32,
        pub descriptorBindingUpdateUnusedWhilePending: VkBool32,
        pub descriptorBindingPartiallyBound: VkBool32,
        pub descriptorBindingVariableDescriptorCount: VkBool32,
        pub runtimeDescriptorArray: VkBool32,
        pub samplerFilterMinmax: VkBool32,
        pub scalarBlockLayout: VkBool32,
        pub imagelessFramebuffer: VkBool32,
        pub uniformBufferStandardLayout: VkBool32,
        pub shaderSubgroupExtendedTypes: VkBool32,
        pub separateDepthStencilLayouts: VkBool32,
        pub hostQueryReset: VkBool32,
        pub timelineSemaphore: VkBool32,
        pub bufferDeviceAddress: VkBool32,
        pub bufferDeviceAddressCaptureReplay: VkBool32,
        pub bufferDeviceAddressMultiDevice: VkBool32,
        pub vulkanMemoryModel: VkBool32,
        pub vulkanMemoryModelDeviceScope: VkBool32,
        pub vulkanMemoryModelAvailabilityVisibilityChains: VkBool32,
        pub shaderOutputViewportIndex: VkBool32,
        pub shaderOutputLayer: VkBool32,
        pub subgroupBroadcastDynamicId: VkBool32,
    }

    /// The features of Vulkan 1.3 a physical device has.
    #[abi(c = "VkPhysicalDeviceVulkan13Features")]
    #[repr(C)]
    pub struct VkPhysicalDeviceVulkan13Features {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub robustImageAccess: VkBool32,
        pub inlineUniformBlock: VkBool32,
        pub descriptorBindingInlineUniformBlockUpdateAfterBind: VkBool32,
        pub pipelineCreationCacheControl: VkBool32,
        pub privateData: VkBool32,
        pub shaderDemoteToHelperInvocation: VkBool32,
        pub shaderTerminateInvocation: VkBool32,
        pub subgroupSizeControl: VkBool32,
        pub computeFullSubgroups: VkBool32,
        pub synchronization2: VkBool32,
        pub textureCompressionASTC_HDR: VkBool32,
        pub shaderZeroInitializeWorkgroupMemory: VkBool32,
        pub dynamicRendering: VkBool32,
        pub shaderIntegerDotProduct: VkBool32,
        pub maintenance4: VkBool32,
    }
}

impl VkPhysicalDeviceProperties2 {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkPhysicalDeviceProperties2 { field, ..VkPhysicalDeviceProperties2::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::PHYSICAL_DEVICE_PROPERTIES_2,
            ..Self::default()
        }
    }
}

impl VkPhysicalDeviceIDProperties {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkPhysicalDeviceIDProperties { field, ..VkPhysicalDeviceIDProperties::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::PHYSICAL_DEVICE_ID_PROPERTIES,
            ..Self::default()
        }
    }
}

impl VkPhysicalDeviceMaintenance3Properties {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkPhysicalDeviceMaintenance3Properties { field, ..VkPhysicalDeviceMaintenance3Properties::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::PHYSICAL_DEVICE_MAINTENANCE_3_PROPERTIES,
            ..Self::default()
        }
    }
}

impl VkPhysicalDeviceExternalMemoryHostPropertiesEXT {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkPhysicalDeviceExternalMemoryHostPropertiesEXT { field, ..VkPhysicalDeviceExternalMemoryHostPropertiesEXT::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::PHYSICAL_DEVICE_EXTERNAL_MEMORY_HOST_PROPERTIES_EXT,
            ..Self::default()
        }
    }
}

impl VkPhysicalDeviceMemoryProperties2 {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkPhysicalDeviceMemoryProperties2 { field, ..VkPhysicalDeviceMemoryProperties2::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::PHYSICAL_DEVICE_MEMORY_PROPERTIES_2,
            ..Self::default()
        }
    }
}

impl VkPhysicalDeviceMemoryBudgetPropertiesEXT {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkPhysicalDeviceMemoryBudgetPropertiesEXT { field, ..VkPhysicalDeviceMemoryBudgetPropertiesEXT::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::PHYSICAL_DEVICE_MEMORY_BUDGET_PROPERTIES_EXT,
            ..Self::default()
        }
    }
}

impl VkQueueFamilyProperties2 {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkQueueFamilyProperties2 { field, ..VkQueueFamilyProperties2::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::QUEUE_FAMILY_PROPERTIES_2,
            ..Self::default()
        }
    }
}

impl VkPhysicalDeviceFeatures2 {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkPhysicalDeviceFeatures2 { field, ..VkPhysicalDeviceFeatures2::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::PHYSICAL_DEVICE_FEATURES_2,
            ..Self::default()
        }
    }
}

impl VkPhysicalDeviceVulkan12Features {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkPhysicalDeviceVulkan12Features { field, ..VkPhysicalDeviceVulkan12Features::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::PHYSICAL_DEVICE_VULKAN_1_2_FEATURES,
            ..Self::default()
        }
    }
}

impl VkPhysicalDeviceVulkan13Features {
    /// The structure with its `sType` written and every other field zero: written
    /// `VkPhysicalDeviceVulkan13Features { field, ..VkPhysicalDeviceVulkan13Features::new() }`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sType: VkStructureType::PHYSICAL_DEVICE_VULKAN_1_3_FEATURES,
            ..Self::default()
        }
    }
}
