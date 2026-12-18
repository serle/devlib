//! The library's structures, laid out as a C compiler lays them out. A reserved field must be
//! zero, and `Default` is all zeros, so one is written `T { field, ..Default::default() }`.
//!
//! A structure or union C leaves unnamed inside another is a type of its own here, named after
//! the field it is.

use core::ffi::{c_char, c_int, c_uchar, c_uint, c_ulonglong, c_ushort, c_void};

use super::{
    CUdevResourceType, CUdeviceptr, CUevent, CUexternalMemoryHandleType,
    CUexternalSemaphoreHandleType, CUgraphExecUpdateResult, CUgraphInstantiateResult, CUgraphNode,
    CUlaunchAttributeID, CUmemAccess_flags, CUmemAllocationHandleType, CUmemAllocationType,
    CUmemLocationType, CUstream, CUstreamBatchMemOpType,
};

/// The value a stream waits for or writes: 32 bits or 64, as the operation says.
#[derive(Clone, Copy)]
#[repr(C)]
pub union CUstreamMemOpValue {
    /// For the 32-bit operations.
    pub value: u32,
    /// For the 64-bit operations.
    pub value64: u64,
}

/// What a device resource holds, by its kind.
#[derive(Clone, Copy)]
#[repr(C)]
pub union CUdevResourceKind {
    /// For `CUdevResourceType::SM`.
    pub sm: CUdevSmResource,
    /// The room the library keeps for kinds to come.
    pub _oversize: [c_uchar; 48],
}

// SAFETY: both members are integers, and zero is a value of each.
unsafe impl devlib::abi::Zeroed for CUstreamMemOpValue {}
// SAFETY: one member is bytes, and the other a structure of integers that `abi!` found `Zeroed`.
unsafe impl devlib::abi::Zeroed for CUdevResourceKind {}

devlib::abi! {
    /// A device's 16-byte identifier.
    #[abi(c = "CUuuid")]
    #[repr(C)]
    pub struct CUuuid {
        /// The bytes.
        pub bytes: [c_char; 16],
    }

    /// Where memory is, or should be.
    #[abi(c = "CUmemLocation")]
    #[repr(C)]
    pub struct CUmemLocation {
        /// A device or the host.
        pub r#type: CUmemLocationType,
        /// The device's number, or the host's NUMA node, as `type` says.
        pub id: c_int,
    }

    /// What one location may do with a mapped range: an element of `cuMemSetAccess`'s array.
    #[abi(c = "CUmemAccessDesc")]
    #[repr(C)]
    pub struct CUmemAccessDesc {
        /// The location.
        pub location: CUmemLocation,
        /// What it may do.
        pub flags: CUmemAccess_flags,
    }

    /// The flags of an allocation's properties.
    #[abi(c = "__typeof__(((CUmemAllocationProp *)0)->allocFlags)")]
    #[repr(C)]
    pub struct CUmemAllocationProp_allocFlags {
        /// How the memory may be compressed; 0 for not at all.
        pub compressionType: c_uchar,
        /// 1 where a network card is to read and write the memory.
        pub gpuDirectRDMACapable: c_uchar,
        /// What the memory is for; 0 for ordinary use.
        pub usage: c_ushort,
        /// Zero.
        pub reserved: [c_uchar; 4],
    }

    /// What `cuMemCreate` is asked for.
    #[abi(c = "CUmemAllocationProp")]
    #[repr(C)]
    pub struct CUmemAllocationProp {
        /// The kind of allocation.
        pub r#type: CUmemAllocationType,
        /// The kinds of handle it will be exported as, one bit each.
        pub requestedHandleTypes: CUmemAllocationHandleType,
        /// Where the memory is to be.
        pub location: CUmemLocation,
        /// Null, on Linux.
        pub win32HandleMetaData: *mut c_void,
        /// The flags.
        pub allocFlags: CUmemAllocationProp_allocFlags,
    }

    /// An event the kernel triggers itself, as a launch attribute's value.
    #[abi(c = "__typeof__(((CUlaunchAttributeValue *)0)->programmaticEvent)")]
    #[repr(C)]
    pub struct CUlaunchAttributeValue_programmaticEvent {
        /// The event.
        pub event: CUevent,
        /// The flags of recording it.
        pub flags: c_int,
        /// Whether it triggers as the kernel's blocks start, not as they end.
        pub triggerAtBlockStart: c_int,
    }

    /// A launch attribute's value: which member holds it is the attribute's `id`. Only the
    /// members a stage sets are named; the rest are written through `pad`.
    #[abi(c = "CUlaunchAttributeValue")]
    #[repr(C)]
    pub union CUlaunchAttributeValue {
        /// The value's 64 bytes.
        pub pad: [c_char; 64],
        /// For `COOPERATIVE`: not 0 where all blocks are to run at once.
        pub cooperative: c_int,
        /// For `PRIORITY`.
        pub priority: c_int,
        /// For `PROGRAMMATIC_EVENT`.
        pub programmaticEvent: CUlaunchAttributeValue_programmaticEvent,
    }

    /// One attribute of a launch.
    #[abi(c = "CUlaunchAttribute")]
    #[repr(C)]
    pub struct CUlaunchAttribute {
        /// Which attribute.
        pub id: CUlaunchAttributeID,
        /// Zero.
        pub pad: [c_char; 4],
        /// Its value.
        pub value: CUlaunchAttributeValue,
    }

    /// What `cuLaunchKernelEx` launches with.
    #[abi(c = "CUlaunchConfig")]
    #[repr(C)]
    pub struct CUlaunchConfig {
        /// The grid's width in blocks.
        pub gridDimX: c_uint,
        /// The grid's height in blocks.
        pub gridDimY: c_uint,
        /// The grid's depth in blocks.
        pub gridDimZ: c_uint,
        /// A block's width in threads.
        pub blockDimX: c_uint,
        /// A block's height in threads.
        pub blockDimY: c_uint,
        /// A block's depth in threads.
        pub blockDimZ: c_uint,
        /// The shared memory each block gets beyond what the kernel declares, in bytes.
        pub sharedMemBytes: c_uint,
        /// The stream the launch is queued on.
        pub hStream: CUstream,
        /// The attributes; null where `numAttrs` is 0.
        pub attrs: *mut CUlaunchAttribute,
        /// How many attributes.
        pub numAttrs: c_uint,
    }

    /// A wait for a word, as one operation of a batch.
    #[abi(c = "struct CUstreamMemOpWaitValueParams_st")]
    #[repr(C)]
    pub struct CUstreamMemOpWaitValueParams {
        /// `WAIT_VALUE_32` or `WAIT_VALUE_64`.
        pub operation: CUstreamBatchMemOpType,
        /// Where the word is, as the device addresses it.
        pub address: CUdeviceptr,
        /// The value compared with: in C a union with no name, of `value` and `value64`.
        #[abi(anonymous)]
        pub value: CUstreamMemOpValue,
        /// The comparison: `CUstreamWaitValue_flags`.
        pub flags: c_uint,
        /// Zero.
        pub alias: CUdeviceptr,
    }

    /// A write of a word, as one operation of a batch.
    #[abi(c = "struct CUstreamMemOpWriteValueParams_st")]
    #[repr(C)]
    pub struct CUstreamMemOpWriteValueParams {
        /// `WRITE_VALUE_32` or `WRITE_VALUE_64`.
        pub operation: CUstreamBatchMemOpType,
        /// Where the word is, as the device addresses it.
        pub address: CUdeviceptr,
        /// The value written: in C a union with no name, of `value` and `value64`.
        #[abi(anonymous)]
        pub value: CUstreamMemOpValue,
        /// `CUstreamWriteValue_flags`.
        pub flags: c_uint,
        /// Zero.
        pub alias: CUdeviceptr,
    }

    /// A flush of another device's writes, as one operation of a batch.
    #[abi(c = "struct CUstreamMemOpFlushRemoteWritesParams_st")]
    #[repr(C)]
    pub struct CUstreamMemOpFlushRemoteWritesParams {
        /// `FLUSH_REMOTE_WRITES`.
        pub operation: CUstreamBatchMemOpType,
        /// Zero.
        pub flags: c_uint,
    }

    /// A memory barrier, as one operation of a batch.
    #[abi(c = "struct CUstreamMemOpMemoryBarrierParams_st")]
    #[repr(C)]
    pub struct CUstreamMemOpMemoryBarrierParams {
        /// `BARRIER`.
        pub operation: CUstreamBatchMemOpType,
        /// Which barrier: 0 for the system's, 1 for the device's own.
        pub flags: c_uint,
    }

    /// One operation of `cuStreamBatchMemOp`: every member starts with `operation`, which says
    /// which member it is.
    #[abi(c = "CUstreamBatchMemOpParams")]
    #[repr(C)]
    pub union CUstreamBatchMemOpParams {
        /// Which operation.
        pub operation: CUstreamBatchMemOpType,
        /// A wait for a word.
        pub waitValue: CUstreamMemOpWaitValueParams,
        /// A write of a word.
        pub writeValue: CUstreamMemOpWriteValueParams,
        /// A flush of another device's writes.
        pub flushRemoteWrites: CUstreamMemOpFlushRemoteWritesParams,
        /// A memory barrier.
        pub memoryBarrier: CUstreamMemOpMemoryBarrierParams,
        /// The operation's 48 bytes.
        pub pad: [u64; 6],
    }

    /// Multiprocessors, as a device resource.
    #[abi(c = "CUdevSmResource")]
    #[repr(C)]
    pub struct CUdevSmResource {
        /// How many.
        pub smCount: c_uint,
    }

    /// A resource of a device, or a share of one: what a green context is described by. The
    /// library fills it in; a program passes it on.
    #[abi(c = "CUdevResource")]
    #[repr(C)]
    pub struct CUdevResource {
        /// The kind of resource.
        pub r#type: CUdevResourceType,
        /// The library's own.
        pub _internal_padding: [c_uchar; 92],
        /// What it holds, by its kind: in C a union with no name, of `sm` and room to grow.
        #[abi(anonymous)]
        pub sm: CUdevResourceKind,
    }

    /// A Windows handle and name, in the handle of an import. Unused on Linux.
    #[abi(c = "__typeof__(((CUDA_EXTERNAL_MEMORY_HANDLE_DESC *)0)->handle.win32)")]
    #[repr(C)]
    pub struct CUDA_EXTERNAL_HANDLE_win32 {
        /// The handle.
        pub handle: *mut c_void,
        /// The object's name.
        pub name: *const c_void,
    }

    /// The handle memory is imported by, as the description's `type` says.
    #[abi(c = "__typeof__(((CUDA_EXTERNAL_MEMORY_HANDLE_DESC *)0)->handle)")]
    #[repr(C)]
    pub union CUDA_EXTERNAL_MEMORY_HANDLE_DESC_handle {
        /// A file descriptor. The library owns it once the import succeeds.
        pub fd: c_int,
        /// A Windows handle.
        pub win32: CUDA_EXTERNAL_HANDLE_win32,
        /// An `NvSciBuf` object.
        pub nvSciBufObject: *const c_void,
    }

    /// What `cuImportExternalMemory` imports.
    #[abi(c = "CUDA_EXTERNAL_MEMORY_HANDLE_DESC")]
    #[repr(C)]
    pub struct CUDA_EXTERNAL_MEMORY_HANDLE_DESC {
        /// The kind of handle.
        pub r#type: CUexternalMemoryHandleType,
        /// The handle.
        pub handle: CUDA_EXTERNAL_MEMORY_HANDLE_DESC_handle,
        /// The memory's size in bytes.
        pub size: c_ulonglong,
        /// 1 where the memory is dedicated to one resource of the exporter; else 0.
        pub flags: c_uint,
        /// Zero.
        pub reserved: [c_uint; 16],
    }

    /// The part of imported memory `cuExternalMemoryGetMappedBuffer` maps.
    #[abi(c = "CUDA_EXTERNAL_MEMORY_BUFFER_DESC")]
    #[repr(C)]
    pub struct CUDA_EXTERNAL_MEMORY_BUFFER_DESC {
        /// Where the part starts in the memory.
        pub offset: c_ulonglong,
        /// Its size in bytes.
        pub size: c_ulonglong,
        /// Zero.
        pub flags: c_uint,
        /// Zero.
        pub reserved: [c_uint; 16],
    }

    /// The handle a semaphore is imported by, as the description's `type` says.
    #[abi(c = "__typeof__(((CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC *)0)->handle)")]
    #[repr(C)]
    pub union CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC_handle {
        /// A file descriptor. The library owns it once the import succeeds.
        pub fd: c_int,
        /// A Windows handle.
        pub win32: CUDA_EXTERNAL_HANDLE_win32,
        /// An `NvSciSync` object.
        pub nvSciSyncObj: *const c_void,
    }

    /// What `cuImportExternalSemaphore` imports.
    #[abi(c = "CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC")]
    #[repr(C)]
    pub struct CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC {
        /// The kind of handle.
        pub r#type: CUexternalSemaphoreHandleType,
        /// The handle.
        pub handle: CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC_handle,
        /// Zero.
        pub flags: c_uint,
        /// Zero.
        pub reserved: [c_uint; 16],
    }

    /// The value of a fence or a timeline semaphore.
    #[abi(c = "__typeof__(((CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS *)0)->params.fence)")]
    #[repr(C)]
    pub struct CUDA_EXTERNAL_SEMAPHORE_PARAMS_fence {
        /// The value signalled, or waited for.
        pub value: c_ulonglong,
    }

    /// An `NvSciSync` fence.
    #[abi(c = "__typeof__(((CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS *)0)->params.nvSciSync)")]
    #[repr(C)]
    pub union CUDA_EXTERNAL_SEMAPHORE_PARAMS_nvSciSync {
        /// The fence.
        pub fence: *mut c_void,
        /// Zero.
        pub reserved: c_ulonglong,
    }

    /// The key a keyed mutex is released with.
    #[abi(c = "__typeof__(((CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS *)0)->params.keyedMutex)")]
    #[repr(C)]
    pub struct CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS_keyedMutex {
        /// The key.
        pub key: c_ulonglong,
    }

    /// What a signal carries, by the semaphore's kind.
    #[abi(c = "__typeof__(((CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS *)0)->params)")]
    #[repr(C)]
    pub struct CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS_params {
        /// For a fence or a timeline semaphore: the value to signal.
        pub fence: CUDA_EXTERNAL_SEMAPHORE_PARAMS_fence,
        /// For `NvSciSync`.
        pub nvSciSync: CUDA_EXTERNAL_SEMAPHORE_PARAMS_nvSciSync,
        /// For a keyed mutex.
        pub keyedMutex: CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS_keyedMutex,
        /// Zero.
        pub reserved: [c_uint; 12],
    }

    /// How one semaphore is signalled: an element of `cuSignalExternalSemaphoresAsync`'s array.
    #[abi(c = "CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS")]
    #[repr(C)]
    pub struct CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS {
        /// What the signal carries.
        pub params: CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS_params,
        /// Zero, but for `NvSciSync`.
        pub flags: c_uint,
        /// Zero.
        pub reserved: [c_uint; 16],
    }

    /// The key a keyed mutex is acquired with, and how long to wait for it.
    #[abi(c = "__typeof__(((CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS *)0)->params.keyedMutex)")]
    #[repr(C)]
    pub struct CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS_keyedMutex {
        /// The key.
        pub key: c_ulonglong,
        /// The time limit in milliseconds.
        pub timeoutMs: c_uint,
    }

    /// What a wait is for, by the semaphore's kind.
    #[abi(c = "__typeof__(((CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS *)0)->params)")]
    #[repr(C)]
    pub struct CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS_params {
        /// For a fence or a timeline semaphore: the value to wait for.
        pub fence: CUDA_EXTERNAL_SEMAPHORE_PARAMS_fence,
        /// For `NvSciSync`.
        pub nvSciSync: CUDA_EXTERNAL_SEMAPHORE_PARAMS_nvSciSync,
        /// For a keyed mutex.
        pub keyedMutex: CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS_keyedMutex,
        /// Zero.
        pub reserved: [c_uint; 10],
    }

    /// How one semaphore is waited for: an element of `cuWaitExternalSemaphoresAsync`'s array.
    #[abi(c = "CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS")]
    #[repr(C)]
    pub struct CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS {
        /// What the wait is for.
        pub params: CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS_params,
        /// Zero, but for `NvSciSync`.
        pub flags: c_uint,
        /// Zero.
        pub reserved: [c_uint; 16],
    }

    /// What `cuGraphInstantiateWithParams` is asked, and what it answers beside its code.
    #[abi(c = "CUDA_GRAPH_INSTANTIATE_PARAMS")]
    #[repr(C)]
    pub struct CUDA_GRAPH_INSTANTIATE_PARAMS {
        /// `CUgraphInstantiate_flags`.
        pub flags: u64,
        /// The stream an upload is queued on, with the `UPLOAD` flag.
        pub hUploadStream: CUstream,
        /// Out: the node at fault, where one is.
        pub hErrNode_out: CUgraphNode,
        /// Out: how it went.
        pub result_out: CUgraphInstantiateResult,
    }

    /// What `cuGraphExecUpdate` answers beside its code.
    #[abi(c = "CUgraphExecUpdateResultInfo")]
    #[repr(C)]
    pub struct CUgraphExecUpdateResultInfo {
        /// How it went.
        pub result: CUgraphExecUpdateResult,
        /// The node of the new graph at fault, where one is.
        pub errorNode: CUgraphNode,
        /// The node of the old graph it was compared with.
        pub errorFromNode: CUgraphNode,
    }
}
