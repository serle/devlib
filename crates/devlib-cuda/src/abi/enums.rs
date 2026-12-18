//! The library's enumerations, each an integer of its own type: a value a newer driver answers
//! is an ordinary value, and a constant is written without its C prefix.
//!
//! Those C passes as `unsigned int` in a signature (the flags of a context, a stream, an
//! event, a wait and a write) have the set operators; a call site writes `.bits()`.

use core::ffi::c_uint;

devlib::abi! {
    /// What `cuDeviceGetAttribute` is asked. The ones a stage asks are named; any other is written by its number.
    #[abi(c = "CUdevice_attribute", prefix = "CU_DEVICE_ATTRIBUTE_")]
    #[repr(transparent)]
    pub struct CUdevice_attribute(pub c_uint);

    impl CUdevice_attribute {
        /// The most threads of one block.
        pub const MAX_THREADS_PER_BLOCK: Self = Self(1);
        /// The shared memory one block may use, in bytes.
        pub const MAX_SHARED_MEMORY_PER_BLOCK: Self = Self(8);
        /// The threads of one warp.
        pub const WARP_SIZE: Self = Self(10);
        /// How many multiprocessors the device has.
        pub const MULTIPROCESSOR_COUNT: Self = Self(16);
        /// Whether a kernel has a time limit: 1 on a device that also drives a display.
        pub const KERNEL_EXEC_TIMEOUT: Self = Self(17);
        /// Whether the device shares the host's memory.
        pub const INTEGRATED: Self = Self(18);
        /// Whether host memory can be mapped into the device's address space.
        pub const CAN_MAP_HOST_MEMORY: Self = Self(19);
        /// Whether one context, one process or any number may use the device.
        pub const COMPUTE_MODE: Self = Self(20);
        /// Whether several kernels can run at once.
        pub const CONCURRENT_KERNELS: Self = Self(31);
        /// Whether the device corrects memory errors.
        pub const ECC_ENABLED: Self = Self(32);
        /// The device's PCI bus number.
        pub const PCI_BUS_ID: Self = Self(33);
        /// The device's PCI device number.
        pub const PCI_DEVICE_ID: Self = Self(34);
        /// Whether the device and the host share one address space.
        pub const UNIFIED_ADDRESSING: Self = Self(41);
        /// The device's PCI domain number.
        pub const PCI_DOMAIN_ID: Self = Self(50);
        /// The major number of the device's architecture.
        pub const COMPUTE_CAPABILITY_MAJOR: Self = Self(75);
        /// The minor number of the device's architecture.
        pub const COMPUTE_CAPABILITY_MINOR: Self = Self(76);
        /// Whether streams have priorities.
        pub const STREAM_PRIORITIES_SUPPORTED: Self = Self(78);
        /// Whether managed memory can be allocated.
        pub const MANAGED_MEMORY: Self = Self(83);
        /// Whether the link to the host carries atomic operations.
        pub const HOST_NATIVE_ATOMIC_SUPPORTED: Self = Self(86);
        /// Whether the device reads pageable host memory without a registration.
        pub const PAGEABLE_MEMORY_ACCESS: Self = Self(88);
        /// Whether the host and the device can use managed memory at the same time.
        pub const CONCURRENT_MANAGED_ACCESS: Self = Self(89);
        /// Whether registered host memory has the same address on the device.
        pub const CAN_USE_HOST_POINTER_FOR_REGISTERED_MEM: Self = Self(91);
        /// Whether a kernel's blocks can be launched to run all at once.
        pub const COOPERATIVE_LAUNCH: Self = Self(95);
        /// Whether a stream can make another device's writes visible in order.
        pub const CAN_FLUSH_REMOTE_WRITES: Self = Self(98);
        /// Whether host memory can be registered.
        pub const HOST_REGISTER_SUPPORTED: Self = Self(99);
        /// Whether address ranges and allocations can be made apart and mapped.
        pub const VIRTUAL_MEMORY_MANAGEMENT_SUPPORTED: Self = Self(102);
        /// Whether an allocation can be exported as a file descriptor.
        pub const HANDLE_TYPE_POSIX_FILE_DESCRIPTOR_SUPPORTED: Self = Self(103);
        /// Whether a network card can read and write mapped allocations.
        pub const GPU_DIRECT_RDMA_WITH_CUDA_VMM_SUPPORTED: Self = Self(110);
        /// Whether read-only host memory can be registered.
        pub const READ_ONLY_HOST_REGISTER_SUPPORTED: Self = Self(113);
        /// Whether a timeline semaphore can be imported.
        pub const TIMELINE_SEMAPHORE_INTEROP_SUPPORTED: Self = Self(114);
        /// Whether a network card can read and write the device's memory.
        pub const GPU_DIRECT_RDMA_SUPPORTED: Self = Self(116);
        /// The ways a network card's writes can be flushed, one bit each.
        pub const GPU_DIRECT_RDMA_FLUSH_WRITES_OPTIONS: Self = Self(117);
        /// How far a network card's writes are ordered without a flush.
        pub const GPU_DIRECT_RDMA_WRITES_ORDERING: Self = Self(118);
        /// Whether a stream can wait for and write 64-bit words.
        pub const CAN_USE_64_BIT_STREAM_MEM_OPS: Self = Self(122);
        /// Whether a stream can wait with the `NOR` comparison.
        pub const CAN_USE_STREAM_WAIT_VALUE_NOR: Self = Self(123);
        /// Whether device memory can be exported as a dma-buf.
        pub const DMA_BUF_SUPPORTED: Self = Self(124);
        /// The device's own NUMA node, or -1.
        pub const NUMA_ID: Self = Self(131);
        /// The NUMA node of the host nearest the device, or -1.
        pub const HOST_NUMA_ID: Self = Self(134);
    }

    /// What `cuPointerGetAttribute` is asked about an address.
    #[abi(c = "CUpointer_attribute", prefix = "CU_POINTER_ATTRIBUTE_")]
    #[repr(transparent)]
    pub struct CUpointer_attribute(pub c_uint);

    impl CUpointer_attribute {
        /// The context the memory was allocated or registered in.
        pub const CONTEXT: Self = Self(1);
        /// Whether the address is the host's, the device's or managed.
        pub const MEMORY_TYPE: Self = Self(2);
        /// The address the device uses for the memory.
        pub const DEVICE_POINTER: Self = Self(3);
        /// The address the host uses for the memory.
        pub const HOST_POINTER: Self = Self(4);
        /// Whether memory operations on the address are synchronous.
        pub const SYNC_MEMOPS: Self = Self(6);
        /// A number unique to the allocation in this process.
        pub const BUFFER_ID: Self = Self(7);
        /// Whether the memory is managed.
        pub const IS_MANAGED: Self = Self(8);
        /// The number of the device the memory is on.
        pub const DEVICE_ORDINAL: Self = Self(9);
        /// Where the address range the address belongs to starts.
        pub const RANGE_START_ADDR: Self = Self(11);
        /// The size of that address range.
        pub const RANGE_SIZE: Self = Self(12);
        /// Whether the address is in a mapped part of its range.
        pub const MAPPED: Self = Self(13);
        /// The kinds of handle the memory can be exported as, one bit each.
        pub const ALLOWED_HANDLE_TYPES: Self = Self(14);
        /// Whether a network card can read and write the memory.
        pub const IS_GPU_DIRECT_RDMA_CAPABLE: Self = Self(15);
        /// What the device may do with the memory.
        pub const ACCESS_FLAGS: Self = Self(16);
        /// The size of the mapping the address is in.
        pub const MAPPING_SIZE: Self = Self(18);
        /// Where the mapping the address is in starts.
        pub const MAPPING_BASE_ADDR: Self = Self(19);
        /// A number unique to the allocation the address is mapped to.
        pub const MEMORY_BLOCK_ID: Self = Self(20);
    }

    /// What `cuMemAdvise` says of a range of managed memory.
    #[abi(c = "CUmem_advise", prefix = "CU_MEM_ADVISE_")]
    #[repr(transparent)]
    pub struct CUmem_advise(pub c_uint);

    impl CUmem_advise {
        /// The range is mostly read.
        pub const SET_READ_MOSTLY: Self = Self(1);
        /// Takes back `SET_READ_MOSTLY`.
        pub const UNSET_READ_MOSTLY: Self = Self(2);
        /// The range should live at the given location.
        pub const SET_PREFERRED_LOCATION: Self = Self(3);
        /// Takes back `SET_PREFERRED_LOCATION`.
        pub const UNSET_PREFERRED_LOCATION: Self = Self(4);
        /// The given location will use the range, so it is kept mapped there.
        pub const SET_ACCESSED_BY: Self = Self(5);
        /// Takes back `SET_ACCESSED_BY`.
        pub const UNSET_ACCESSED_BY: Self = Self(6);
    }

    /// Where memory is: on a device, or on the host.
    #[abi(c = "CUmemLocationType", prefix = "CU_MEM_LOCATION_TYPE_")]
    #[repr(transparent)]
    pub struct CUmemLocationType(pub c_uint);

    impl CUmemLocationType {
        /// No location.
        pub const INVALID: Self = Self(0);
        /// A device; the location's `id` is its number.
        pub const DEVICE: Self = Self(1);
        /// The host; `id` is ignored.
        pub const HOST: Self = Self(2);
        /// A NUMA node of the host; `id` is the node.
        pub const HOST_NUMA: Self = Self(3);
        /// The NUMA node of the calling thread.
        pub const HOST_NUMA_CURRENT: Self = Self(4);
    }

    /// The kind of an allocation made by `cuMemCreate`.
    #[abi(c = "CUmemAllocationType", prefix = "CU_MEM_ALLOCATION_TYPE_")]
    #[repr(transparent)]
    pub struct CUmemAllocationType(pub c_uint);

    impl CUmemAllocationType {
        /// No kind.
        pub const INVALID: Self = Self(0);
        /// Memory that stays where it is.
        pub const PINNED: Self = Self(1);
    }

    /// The kind of handle an allocation is shared with another process by.
    #[abi(c = "CUmemAllocationHandleType", flags, prefix = "CU_MEM_HANDLE_TYPE_")]
    #[repr(transparent)]
    pub struct CUmemAllocationHandleType(pub c_uint);

    impl CUmemAllocationHandleType {
        /// The allocation is not shared.
        pub const NONE: Self = Self(0);
        /// A file descriptor (an `int`).
        pub const POSIX_FILE_DESCRIPTOR: Self = Self(1);
        /// A Windows handle.
        pub const WIN32: Self = Self(2);
        /// A Windows kernel-mode handle.
        pub const WIN32_KMT: Self = Self(4);
        /// A handle that crosses machines.
        pub const FABRIC: Self = Self(8);
    }

    /// What a location may do with a mapped range.
    #[abi(c = "CUmemAccess_flags", prefix = "CU_MEM_ACCESS_FLAGS_PROT_")]
    #[repr(transparent)]
    pub struct CUmemAccess_flags(pub c_uint);

    impl CUmemAccess_flags {
        /// Nothing.
        pub const NONE: Self = Self(0);
        /// Read it.
        pub const READ: Self = Self(1);
        /// Read and write it.
        pub const READWRITE: Self = Self(3);
    }

    /// Which size `cuMemGetAllocationGranularity` answers.
    #[abi(c = "CUmemAllocationGranularity_flags", prefix = "CU_MEM_ALLOC_GRANULARITY_")]
    #[repr(transparent)]
    pub struct CUmemAllocationGranularity_flags(pub c_uint);

    impl CUmemAllocationGranularity_flags {
        /// The smallest an allocation can be.
        pub const MINIMUM: Self = Self(0);
        /// The size that performs best.
        pub const RECOMMENDED: Self = Self(1);
    }

    /// The kind of handle `cuMemGetHandleForAddressRange` answers.
    #[abi(c = "CUmemRangeHandleType", prefix = "CU_MEM_RANGE_HANDLE_TYPE_")]
    #[repr(transparent)]
    pub struct CUmemRangeHandleType(pub c_uint);

    impl CUmemRangeHandleType {
        /// A dma-buf, as a file descriptor.
        pub const DMA_BUF_FD: Self = Self(1);
    }

    /// Whose memory `cuFlushGPUDirectRDMAWrites` flushes writes to.
    #[abi(c = "CUflushGPUDirectRDMAWritesTarget", prefix = "CU_FLUSH_GPU_DIRECT_RDMA_WRITES_TARGET_")]
    #[repr(transparent)]
    pub struct CUflushGPUDirectRDMAWritesTarget(pub c_uint);

    impl CUflushGPUDirectRDMAWritesTarget {
        /// The current context's device.
        pub const CURRENT_CTX: Self = Self(0);
    }

    /// Who sees the writes once `cuFlushGPUDirectRDMAWrites` returns.
    #[abi(c = "CUflushGPUDirectRDMAWritesScope", prefix = "CU_FLUSH_GPU_DIRECT_RDMA_WRITES_TO_")]
    #[repr(transparent)]
    pub struct CUflushGPUDirectRDMAWritesScope(pub c_uint);

    impl CUflushGPUDirectRDMAWritesScope {
        /// The context that owns the memory.
        pub const OWNER: Self = Self(100);
        /// Every device.
        pub const ALL_DEVICES: Self = Self(200);
    }

    /// An option of loading a module or a library, with its value in the array beside it.
    #[abi(c = "CUjit_option", prefix = "CU_JIT_")]
    #[repr(transparent)]
    pub struct CUjit_option(pub c_uint);

    impl CUjit_option {
        /// The most registers a thread may use.
        pub const MAX_REGISTERS: Self = Self(0);
        /// The threads per block the code is compiled for.
        pub const THREADS_PER_BLOCK: Self = Self(1);
        /// Out: the time the compiler took, in milliseconds.
        pub const WALL_TIME: Self = Self(2);
        /// A buffer for the compiler's messages.
        pub const INFO_LOG_BUFFER: Self = Self(3);
        /// That buffer's size; out, the bytes written.
        pub const INFO_LOG_BUFFER_SIZE_BYTES: Self = Self(4);
        /// A buffer for the compiler's errors.
        pub const ERROR_LOG_BUFFER: Self = Self(5);
        /// That buffer's size; out, the bytes written.
        pub const ERROR_LOG_BUFFER_SIZE_BYTES: Self = Self(6);
        /// 0 to 4; 4 is the default.
        pub const OPTIMIZATION_LEVEL: Self = Self(7);
        /// Compile for the current context's device.
        pub const TARGET_FROM_CUCONTEXT: Self = Self(8);
        /// The architecture to compile for.
        pub const TARGET: Self = Self(9);
        /// What to do when no code matches the device.
        pub const FALLBACK_STRATEGY: Self = Self(10);
        /// Whether to keep debugging information.
        pub const GENERATE_DEBUG_INFO: Self = Self(11);
        /// Whether the log is verbose.
        pub const LOG_VERBOSE: Self = Self(12);
        /// Whether to keep line numbers.
        pub const GENERATE_LINE_INFO: Self = Self(13);
        /// How the compiler's cache is used.
        pub const CACHE_MODE: Self = Self(14);
    }

    /// An option of `cuLibraryLoadData`.
    #[abi(c = "CUlibraryOption", prefix = "CU_LIBRARY_")]
    #[repr(transparent)]
    pub struct CUlibraryOption(pub c_uint);

    impl CUlibraryOption {
        /// A table of the library's functions and data, for the host.
        pub const HOST_UNIVERSAL_FUNCTION_AND_DATA_TABLE: Self = Self(0);
        /// The image stays valid until the library is unloaded, so it is not copied.
        pub const BINARY_IS_PRESERVED: Self = Self(1);
    }

    /// Which threads may not make calls that cannot be captured, while a stream is captured.
    #[abi(c = "CUstreamCaptureMode", prefix = "CU_STREAM_CAPTURE_MODE_")]
    #[repr(transparent)]
    pub struct CUstreamCaptureMode(pub c_uint);

    impl CUstreamCaptureMode {
        /// Any thread of the process.
        pub const GLOBAL: Self = Self(0);
        /// The capturing thread.
        pub const THREAD_LOCAL: Self = Self(1);
        /// None: such calls are let through.
        pub const RELAXED: Self = Self(2);
    }

    /// The kind of a device resource.
    #[abi(c = "CUdevResourceType", prefix = "CU_DEV_RESOURCE_TYPE_")]
    #[repr(transparent)]
    pub struct CUdevResourceType(pub c_uint);

    impl CUdevResourceType {
        /// None.
        pub const INVALID: Self = Self(0);
        /// Multiprocessors.
        pub const SM: Self = Self(1);
    }

    /// One operation of `cuStreamBatchMemOp`.
    #[abi(c = "CUstreamBatchMemOpType", prefix = "CU_STREAM_MEM_OP_")]
    #[repr(transparent)]
    pub struct CUstreamBatchMemOpType(pub c_uint);

    impl CUstreamBatchMemOpType {
        /// Hold the stream until a 32-bit word meets the comparison.
        pub const WAIT_VALUE_32: Self = Self(1);
        /// Write a 32-bit word.
        pub const WRITE_VALUE_32: Self = Self(2);
        /// Make another device's writes visible to the work that follows.
        pub const FLUSH_REMOTE_WRITES: Self = Self(3);
        /// Hold the stream until a 64-bit word meets the comparison.
        pub const WAIT_VALUE_64: Self = Self(4);
        /// Write a 64-bit word.
        pub const WRITE_VALUE_64: Self = Self(5);
        /// A memory barrier between the work before and after.
        pub const BARRIER: Self = Self(6);
    }

    /// The kind of handle memory is imported by.
    #[abi(c = "CUexternalMemoryHandleType", prefix = "CU_EXTERNAL_MEMORY_HANDLE_TYPE_")]
    #[repr(transparent)]
    pub struct CUexternalMemoryHandleType(pub c_uint);

    impl CUexternalMemoryHandleType {
        /// A file descriptor that only the exporting API understands.
        pub const OPAQUE_FD: Self = Self(1);
        /// A Windows handle.
        pub const OPAQUE_WIN32: Self = Self(2);
        /// A Windows kernel-mode handle.
        pub const OPAQUE_WIN32_KMT: Self = Self(3);
        /// A Direct3D 12 heap.
        pub const D3D12_HEAP: Self = Self(4);
        /// A Direct3D 12 resource.
        pub const D3D12_RESOURCE: Self = Self(5);
        /// A Direct3D 11 resource.
        pub const D3D11_RESOURCE: Self = Self(6);
        /// A Direct3D 11 resource by kernel-mode handle.
        pub const D3D11_RESOURCE_KMT: Self = Self(7);
        /// An `NvSciBuf` object.
        pub const NVSCIBUF: Self = Self(8);
    }

    /// The kind of handle a semaphore is imported by.
    #[abi(c = "CUexternalSemaphoreHandleType", prefix = "CU_EXTERNAL_SEMAPHORE_HANDLE_TYPE_")]
    #[repr(transparent)]
    pub struct CUexternalSemaphoreHandleType(pub c_uint);

    impl CUexternalSemaphoreHandleType {
        /// A file descriptor that only the exporting API understands.
        pub const OPAQUE_FD: Self = Self(1);
        /// A Windows handle.
        pub const OPAQUE_WIN32: Self = Self(2);
        /// A Windows kernel-mode handle.
        pub const OPAQUE_WIN32_KMT: Self = Self(3);
        /// A Direct3D 12 fence.
        pub const D3D12_FENCE: Self = Self(4);
        /// A Direct3D 11 fence.
        pub const D3D11_FENCE: Self = Self(5);
        /// An `NvSciSync` object.
        pub const NVSCISYNC: Self = Self(6);
        /// A Direct3D 11 keyed mutex.
        pub const D3D11_KEYED_MUTEX: Self = Self(7);
        /// A Direct3D 11 keyed mutex by kernel-mode handle.
        pub const D3D11_KEYED_MUTEX_KMT: Self = Self(8);
        /// A timeline semaphore, as a file descriptor.
        pub const TIMELINE_SEMAPHORE_FD: Self = Self(9);
        /// A timeline semaphore, as a Windows handle.
        pub const TIMELINE_SEMAPHORE_WIN32: Self = Self(10);
    }

    /// How instantiating a graph went.
    #[abi(c = "CUgraphInstantiateResult", prefix = "CUDA_GRAPH_INSTANTIATE_")]
    #[repr(transparent)]
    pub struct CUgraphInstantiateResult(pub c_uint);

    impl CUgraphInstantiateResult {
        /// The executable graph was made.
        pub const SUCCESS: Self = Self(0);
        /// It failed for a reason not listed.
        pub const ERROR: Self = Self(1);
        /// The graph has a cycle or another fault of shape.
        pub const INVALID_STRUCTURE: Self = Self(2);
        /// A node cannot be launched the way the flags ask.
        pub const NODE_OPERATION_NOT_SUPPORTED: Self = Self(3);
        /// The graph spans contexts, which the flags do not allow.
        pub const MULTIPLE_CTXS_NOT_SUPPORTED: Self = Self(4);
    }

    /// How updating an executable graph went.
    #[abi(c = "CUgraphExecUpdateResult", prefix = "CU_GRAPH_EXEC_UPDATE_")]
    #[repr(transparent)]
    pub struct CUgraphExecUpdateResult(pub c_uint);

    impl CUgraphExecUpdateResult {
        /// The executable graph was updated.
        pub const SUCCESS: Self = Self(0);
        /// It failed for a reason not listed.
        pub const ERROR: Self = Self(1);
        /// The graph's shape changed.
        pub const ERROR_TOPOLOGY_CHANGED: Self = Self(2);
        /// A node changed its kind.
        pub const ERROR_NODE_TYPE_CHANGED: Self = Self(3);
        /// A kernel node names another function.
        pub const ERROR_FUNCTION_CHANGED: Self = Self(4);
        /// A node's parameters changed in a way an update cannot follow.
        pub const ERROR_PARAMETERS_CHANGED: Self = Self(5);
        /// Something about a node cannot be updated.
        pub const ERROR_NOT_SUPPORTED: Self = Self(6);
        /// A kernel node's function changed in a way an update cannot follow.
        pub const ERROR_UNSUPPORTED_FUNCTION_CHANGE: Self = Self(7);
        /// A node's attributes changed.
        pub const ERROR_ATTRIBUTES_CHANGED: Self = Self(8);
    }

    /// Which attribute of a launch a `CUlaunchAttribute` sets.
    #[abi(c = "CUlaunchAttributeID", prefix = "CU_LAUNCH_ATTRIBUTE_")]
    #[repr(transparent)]
    pub struct CUlaunchAttributeID(pub c_uint);

    impl CUlaunchAttributeID {
        /// None: the attribute is skipped.
        pub const IGNORE: Self = Self(0);
        /// A window of memory kept in the cache.
        pub const ACCESS_POLICY_WINDOW: Self = Self(1);
        /// Whether all blocks run at once.
        pub const COOPERATIVE: Self = Self(2);
        /// How a wait for the stream waits.
        pub const SYNCHRONIZATION_POLICY: Self = Self(3);
        /// The size of a cluster of blocks.
        pub const CLUSTER_DIMENSION: Self = Self(4);
        /// How clusters are scheduled.
        pub const CLUSTER_SCHEDULING_POLICY_PREFERENCE: Self = Self(5);
        /// Whether the next kernel may start before this one ends.
        pub const PROGRAMMATIC_STREAM_SERIALIZATION: Self = Self(6);
        /// An event the kernel triggers itself.
        pub const PROGRAMMATIC_EVENT: Self = Self(7);
        /// The launch's priority.
        pub const PRIORITY: Self = Self(8);
        /// Which memory domains the launch's domains stand for.
        pub const MEM_SYNC_DOMAIN_MAP: Self = Self(9);
        /// The memory domain the launch is in.
        pub const MEM_SYNC_DOMAIN: Self = Self(10);
        /// An event complete once every block has started.
        pub const LAUNCH_COMPLETION_EVENT: Self = Self(12);
        /// Whether a kernel may update the node.
        pub const DEVICE_UPDATABLE_KERNEL_NODE: Self = Self(13);
    }

    /// What the getter says of a name beside its answer.
    #[abi(c = "CUdriverProcAddressQueryResult", prefix = "CU_GET_PROC_ADDRESS_")]
    #[repr(transparent)]
    pub struct CUdriverProcAddressQueryResult(pub c_uint);

    impl CUdriverProcAddressQueryResult {
        /// The function was found.
        pub const SUCCESS: Self = Self(0);
        /// The driver has no function of that name.
        pub const SYMBOL_NOT_FOUND: Self = Self(1);
        /// The name appeared in a later version than the one asked at.
        pub const VERSION_NOT_SUFFICIENT: Self = Self(2);
    }

    /// The flags of creating a context.
    #[abi(c = "CUctx_flags", flags, prefix = "CU_CTX_")]
    #[repr(transparent)]
    pub struct CUctx_flags(pub c_uint);

    impl CUctx_flags {
        /// Spin or yield while waiting, as the driver sees fit.
        pub const SCHED_AUTO: Self = Self(0);
        /// Spin while waiting for the device.
        pub const SCHED_SPIN: Self = Self(1);
        /// Yield the thread while waiting.
        pub const SCHED_YIELD: Self = Self(2);
        /// Block the thread while waiting.
        pub const SCHED_BLOCKING_SYNC: Self = Self(4);
        /// No longer has an effect.
        pub const MAP_HOST: Self = Self(8);
        /// Keep local memory after a launch.
        pub const LMEM_RESIZE_TO_MAX: Self = Self(16);
        /// Dump the device's state on an exception.
        pub const COREDUMP_ENABLE: Self = Self(32);
        /// Let a pipe ask for a dump.
        pub const USER_COREDUMP_ENABLE: Self = Self(64);
        /// Make memory operations on the context synchronous.
        pub const SYNC_MEMOPS: Self = Self(128);
    }

    /// The flags of creating a stream.
    #[abi(c = "CUstream_flags", flags, prefix = "CU_STREAM_")]
    #[repr(transparent)]
    pub struct CUstream_flags(pub c_uint);

    impl CUstream_flags {
        /// A stream that waits for the default stream's work.
        pub const DEFAULT: Self = Self(0);
        /// A stream that does not.
        pub const NON_BLOCKING: Self = Self(1);
    }

    /// The flags of creating an event.
    #[abi(c = "CUevent_flags", flags, prefix = "CU_EVENT_")]
    #[repr(transparent)]
    pub struct CUevent_flags(pub c_uint);

    impl CUevent_flags {
        /// Spin while waiting for the event.
        pub const DEFAULT: Self = Self(0);
        /// Block the thread while waiting for the event.
        pub const BLOCKING_SYNC: Self = Self(1);
        /// Keep no time, which makes recording cheaper.
        pub const DISABLE_TIMING: Self = Self(2);
        /// The event may be shared with another process.
        pub const INTERPROCESS: Self = Self(4);
    }

    /// The flags of `cuStreamWaitEvent`.
    #[abi(c = "CUevent_wait_flags", flags, prefix = "CU_EVENT_WAIT_")]
    #[repr(transparent)]
    pub struct CUevent_wait_flags(pub c_uint);

    impl CUevent_wait_flags {
        /// Wait for the event as recorded when the call is made.
        pub const DEFAULT: Self = Self(0);
        /// While capturing: wait for an event outside the graph.
        pub const EXTERNAL: Self = Self(1);
    }

    /// The flags of `cuMemAllocManaged`.
    #[abi(c = "CUmemAttach_flags", flags, prefix = "CU_MEM_ATTACH_")]
    #[repr(transparent)]
    pub struct CUmemAttach_flags(pub c_uint);

    impl CUmemAttach_flags {
        /// Any stream of any device may use the memory.
        pub const GLOBAL: Self = Self(1);
        /// No stream may, until one is attached.
        pub const HOST: Self = Self(2);
        /// Only the stream it is attached to may.
        pub const SINGLE: Self = Self(4);
    }

    /// How `cuStreamWaitValue32` and its kin compare the word with the value.
    #[abi(c = "CUstreamWaitValue_flags", flags, prefix = "CU_STREAM_WAIT_VALUE_")]
    #[repr(transparent)]
    pub struct CUstreamWaitValue_flags(pub c_uint);

    impl CUstreamWaitValue_flags {
        /// Go on when the word is at or past the value, counting cyclically.
        pub const GEQ: Self = Self(0);
        /// Go on when the word equals the value.
        pub const EQ: Self = Self(1);
        /// Go on when the word and the value share a set bit.
        pub const AND: Self = Self(2);
        /// Go on when no bit is set in the word or the value.
        pub const NOR: Self = Self(3);
        /// First make another device's writes visible.
        pub const FLUSH: Self = Self(1 << 30);
    }

    /// The flags of `cuStreamWriteValue32` and its kin.
    #[abi(c = "CUstreamWriteValue_flags", flags, prefix = "CU_STREAM_WRITE_VALUE_")]
    #[repr(transparent)]
    pub struct CUstreamWriteValue_flags(pub c_uint);

    impl CUstreamWriteValue_flags {
        /// A memory barrier, then the write.
        pub const DEFAULT: Self = Self(0);
        /// The write alone.
        pub const NO_MEMORY_BARRIER: Self = Self(1);
    }

    /// The flags of instantiating a graph.
    #[abi(c = "CUgraphInstantiate_flags", flags, prefix = "CUDA_GRAPH_INSTANTIATE_FLAG_")]
    #[repr(transparent)]
    pub struct CUgraphInstantiate_flags(pub c_uint);

    impl CUgraphInstantiate_flags {
        /// Free the graph's unfreed allocations before each launch.
        pub const AUTO_FREE_ON_LAUNCH: Self = Self(1);
        /// Upload the graph to the device at once.
        pub const UPLOAD: Self = Self(2);
        /// Make the graph launchable from a kernel.
        pub const DEVICE_LAUNCH: Self = Self(4);
        /// Run each node at its own priority.
        pub const USE_NODE_PRIORITY: Self = Self(8);
    }

    /// The flags of `cuMemHostAlloc`. C has them as plain numbers, so the type is this crate's.
    #[abi(c = "unsigned int", flags, prefix = "CU_MEMHOSTALLOC_")]
    #[repr(transparent)]
    pub struct MemHostAllocFlags(pub c_uint);

    impl MemHostAllocFlags {
        /// The memory is pinned for every context, not only the current one.
        pub const PORTABLE: Self = Self(0x01);
        /// The memory is mapped into the device's address space:
        /// `cuMemHostGetDevicePointer` answers where.
        pub const DEVICEMAP: Self = Self(0x02);
        /// The memory is write-combined: quick for the device to read, slow for the host.
        pub const WRITECOMBINED: Self = Self(0x04);
    }

    /// The flags of `cuMemHostRegister`. C has them as plain numbers, so the type is this
    /// crate's.
    #[abi(c = "unsigned int", flags, prefix = "CU_MEMHOSTREGISTER_")]
    #[repr(transparent)]
    pub struct MemHostRegisterFlags(pub c_uint);

    impl MemHostRegisterFlags {
        /// The memory is pinned for every context, not only the current one.
        pub const PORTABLE: Self = Self(0x01);
        /// The memory is mapped into the device's address space.
        pub const DEVICEMAP: Self = Self(0x02);
        /// The range is a device's registers or memory, not the host's.
        pub const IOMEMORY: Self = Self(0x04);
        /// The pages are read-only: without it, registering such pages answers
        /// `INVALID_VALUE`.
        pub const READ_ONLY: Self = Self(0x08);
    }
}
