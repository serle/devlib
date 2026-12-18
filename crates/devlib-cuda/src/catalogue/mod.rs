//! The library's entries, one per C function: what a stage that stages memory on a GPU, runs
//! kernels on it or shares its memory with a network card calls.
//!
//! Every row names one exact symbol. C's `cuMemAlloc` is a macro for `cuMemAlloc_v2`, and the
//! getter knows only the unsuffixed name, so such a row has a `c_name` and is asked for at its
//! own `since`: the version from which that name means that symbol.
//!
//! The rows come in two files, this one and `memory.rs`, which holds the first half and the
//! block's own keys.

#![expect(
    non_snake_case,
    reason = "each method and argument keeps its C name, so the manual reads across"
)]

use core::ffi::{c_char, c_int, c_uchar, c_uint, c_ulonglong, c_void};

use crate::abi;
use crate::library::Cuda;

#[macro_use]
mod memory;

catalogue_with! {
    // Streams.
    /// Creates a stream. Destroyed once, with `cuStreamDestroy_v2`.
    cuStreamCreate: {
        since: 2000,
        signature: unsafe extern "C" fn(
            phStream: *mut abi::CUstream, Flags: c_uint,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [OUT_OF_MEMORY], misuse: MISUSE,
        async_error: LATE, on: none, moves_ownership: true, refused_writes: nothing,
    },
    /// Creates a stream of the given priority.
    cuStreamCreateWithPriority: {
        since: 5050,
        signature: unsafe extern "C" fn(
            phStream: *mut abi::CUstream, flags: c_uint, priority: c_int,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [OUT_OF_MEMORY], misuse: MISUSE,
        async_error: LATE, on: none, moves_ownership: true, refused_writes: nothing,
    },
    /// Destroys a stream. Work still queued runs first, and so do its callbacks, after this
    /// returns.
    cuStreamDestroy_v2: {
        c_name: "cuStreamDestroy", since: 4000,
        signature: unsafe extern "C" fn(hStream: abi::CUstream) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hStream, dispatches: none,
        moves_ownership: true, undoes: true,
    },
    /// Whether the stream is empty: `SUCCESS`, or `NOT_READY`. Either may instead be an error of
    /// earlier work.
    cuStreamQuery: {
        since: 2000,
        signature: unsafe extern "C" fn(hStream: abi::CUstream) -> abi::CUresult,
        fails: { code: returned, except: [NOT_READY] }, misuse: MISUSE, async_error: LATE,
        on: hStream, dispatches: none, moves_ownership: false, poll: { empty: NOT_READY },
    },
    /// Waits until the stream is empty.
    cuStreamSynchronize: {
        since: 2000,
        signature: unsafe extern "C" fn(hStream: abi::CUstream) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hStream, dispatches: none,
        moves_ownership: false, may_wait: true,
    },
    /// Queues a wait: work queued after it starts when the event is complete.
    cuStreamWaitEvent: {
        since: 3020,
        signature: unsafe extern "C" fn(
            hStream: abi::CUstream, hEvent: abi::CUevent, Flags: c_uint,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hStream, dispatches: none,
        moves_ownership: true, may_wait: true,
    },
    /// Queues a write of a 32-bit word of mapped memory, after the work before it.
    cuStreamWriteValue32_v2: {
        c_name: "cuStreamWriteValue32", since: 11070,
        signature: unsafe extern "C" fn(
            stream: abi::CUstream, addr: abi::CUdeviceptr, value: u32, flags: c_uint,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [NOT_SUPPORTED], misuse: MISUSE,
        async_error: LATE, on: stream, dispatches: none, moves_ownership: true, may_wait: true,
    },
    /// Queues a write of a 64-bit word of mapped memory, after the work before it.
    cuStreamWriteValue64_v2: {
        c_name: "cuStreamWriteValue64", since: 11070,
        signature: unsafe extern "C" fn(
            stream: abi::CUstream, addr: abi::CUdeviceptr, value: u64, flags: c_uint,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [NOT_SUPPORTED], misuse: MISUSE,
        async_error: LATE, on: stream, dispatches: none, moves_ownership: true, may_wait: true,
    },
    /// Queues a wait: the stream holds until a 32-bit word of mapped memory meets the comparison
    /// `flags` name.
    cuStreamWaitValue32_v2: {
        c_name: "cuStreamWaitValue32", since: 11070,
        signature: unsafe extern "C" fn(
            stream: abi::CUstream, addr: abi::CUdeviceptr, value: u32, flags: c_uint,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [NOT_SUPPORTED], misuse: MISUSE,
        async_error: LATE, on: stream, dispatches: none, moves_ownership: true, may_wait: true,
    },
    /// Queues a wait: the stream holds until a 64-bit word of mapped memory meets the comparison
    /// `flags` name.
    cuStreamWaitValue64_v2: {
        c_name: "cuStreamWaitValue64", since: 11070,
        signature: unsafe extern "C" fn(
            stream: abi::CUstream, addr: abi::CUdeviceptr, value: u64, flags: c_uint,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [NOT_SUPPORTED], misuse: MISUSE,
        async_error: LATE, on: stream, dispatches: none, moves_ownership: true, may_wait: true,
    },
    /// Queues up to 255 waits and writes of words at once: all of them, or none.
    cuStreamBatchMemOp_v2: {
        c_name: "cuStreamBatchMemOp", since: 11070,
        signature: unsafe extern "C" fn(
            stream: abi::CUstream, count: c_uint,
            paramArray: *mut abi::CUstreamBatchMemOpParams, flags: c_uint,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [NOT_SUPPORTED], misuse: MISUSE,
        async_error: LATE, on: stream, moves_ownership: true, refused_writes: nothing,
        dispatches: none,
        may_wait: true,
    },
    /// Queues a call of the program's `function` with `userData`, on a thread of the library's. On
    /// an answer that is not `SUCCESS` the library did not take `userData`.
    ///
    /// The function is not called where the context has an error (a kernel crashed, the device
    /// was lost) before the stream reaches it: hence `at_most_once`. `cuStreamAddCallback`'s
    /// is called even then.
    cuLaunchHostFunc: {
        since: 10000,
        signature: unsafe extern "C" fn(
            hStream: abi::CUstream, function: abi::CUhostFn, userData: *mut c_void,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [NOT_SUPPORTED], misuse: MISUSE,
        async_error: LATE, on: hStream, dispatches: none, moves_ownership: true,
        refused_writes: nothing,
        calls_back: { with: function, context: userData, times: at_most_once, runs_in: library_thread },
        lends: { memory: [], until: calls_back, refused: handed_back },
    },
    /// As `cuLaunchHostFunc`, with a callback that is also told whether earlier work failed: it
    /// runs even after a kernel crashed.
    cuStreamAddCallback: {
        since: 5000,
        signature: unsafe extern "C" fn(
            hStream: abi::CUstream, callback: abi::CUstreamCallback, userData: *mut c_void,
            flags: c_uint,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [NOT_SUPPORTED], misuse: MISUSE,
        async_error: LATE, on: hStream, dispatches: none, moves_ownership: true,
        refused_writes: nothing,
        calls_back: { with: callback, context: userData, times: once, runs_in: library_thread },
        lends: { memory: [], until: calls_back, refused: handed_back },
    },

    // Events.
    /// Creates an event. Destroyed once, with `cuEventDestroy_v2`.
    cuEventCreate: {
        since: 2000,
        signature: unsafe extern "C" fn(
            phEvent: *mut abi::CUevent, Flags: c_uint,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [OUT_OF_MEMORY], misuse: MISUSE,
        async_error: LATE, on: none, moves_ownership: true, refused_writes: nothing,
    },
    /// Queues the event on the stream: it is complete when the work before it is.
    cuEventRecord: {
        since: 2000,
        signature: unsafe extern "C" fn(
            hEvent: abi::CUevent, hStream: abi::CUstream,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hEvent,
        moves_ownership: true, may_wait: true,
    },
    /// Whether the event is complete: `SUCCESS`, or `NOT_READY`.
    cuEventQuery: {
        since: 2000,
        signature: unsafe extern "C" fn(hEvent: abi::CUevent) -> abi::CUresult,
        fails: { code: returned, except: [NOT_READY] }, misuse: MISUSE, async_error: LATE,
        on: hEvent, moves_ownership: false, poll: { empty: NOT_READY },
    },
    /// Waits until the event is complete.
    cuEventSynchronize: {
        since: 2000,
        signature: unsafe extern "C" fn(hEvent: abi::CUevent) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hEvent,
        moves_ownership: false, may_wait: true,
    },
    /// The milliseconds between two complete events; `NOT_READY` while either is not.
    cuEventElapsedTime: {
        since: 2000,
        signature: unsafe extern "C" fn(
            pMilliseconds: *mut f32, hStart: abi::CUevent, hEnd: abi::CUevent,
        ) -> abi::CUresult,
        fails: { code: returned, except: [NOT_READY] }, misuse: MISUSE, async_error: LATE, on: hEnd,
        moves_ownership: false,
    },
    /// Destroys an event.
    cuEventDestroy_v2: {
        c_name: "cuEventDestroy", since: 4000,
        signature: unsafe extern "C" fn(hEvent: abi::CUevent) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hEvent,
        moves_ownership: true, undoes: true,
    },

    // Modules, libraries of kernels, and launches.
    /// Loads a module from an image in memory: a cubin, or PTX text ending in a NUL. Waits for
    /// every stream of the context. Unloaded with `cuModuleUnload`.
    cuModuleLoadData: {
        since: 2000,
        signature: unsafe extern "C" fn(
            module: *mut abi::CUmodule, image: *const c_void,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [OUT_OF_MEMORY, NO_BINARY_FOR_GPU],
        misuse: MISUSE, async_error: LATE, on: none, moves_ownership: true, refused_writes: nothing,
        may_wait: true,
    },
    /// As `cuModuleLoadData`, with options for the compiler, each with its value beside it.
    cuModuleLoadDataEx: {
        since: 2010,
        signature: unsafe extern "C" fn(
            module: *mut abi::CUmodule, image: *const c_void, numOptions: c_uint,
            options: *mut abi::CUjit_option, optionValues: *mut *mut c_void,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [OUT_OF_MEMORY, NO_BINARY_FOR_GPU],
        misuse: MISUSE, async_error: LATE, on: none, moves_ownership: true, refused_writes: nothing,
        may_wait: true,
    },
    /// The kernel called `name` in the module.
    cuModuleGetFunction: {
        since: 2000,
        signature: unsafe extern "C" fn(
            hfunc: *mut abi::CUfunction, hmod: abi::CUmodule, name: *const c_char,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hmod,
        moves_ownership: false,
    },
    /// The address and size of the module's global called `name`.
    cuModuleGetGlobal_v2: {
        c_name: "cuModuleGetGlobal", since: 3020,
        signature: unsafe extern "C" fn(
            dptr: *mut abi::CUdeviceptr, bytes: *mut usize, hmod: abi::CUmodule,
            name: *const c_char,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hmod,
        moves_ownership: false,
    },
    /// Unloads a module. Waits for every stream of the context.
    cuModuleUnload: {
        since: 2000,
        signature: unsafe extern "C" fn(hmod: abi::CUmodule) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hmod,
        moves_ownership: true, undoes: true, may_wait: true,
    },
    /// Loads a library of kernels from an image in memory, without a context. Its kernels' code is
    /// loaded at their first launch. Unloaded with `cuLibraryUnload`.
    cuLibraryLoadData: {
        since: 12000,
        signature: unsafe extern "C" fn(
            library: *mut abi::CUlibrary, code: *const c_void,
            jitOptions: *mut abi::CUjit_option, jitOptionsValues: *mut *mut c_void,
            numJitOptions: c_uint, libraryOptions: *mut abi::CUlibraryOption,
            libraryOptionValues: *mut *mut c_void, numLibraryOptions: c_uint,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [OUT_OF_MEMORY], misuse: MISUSE, on: none,
        moves_ownership: true, refused_writes: nothing,
    },
    /// The kernel called `name` in the library. A launch takes it cast to a `CUfunction`.
    cuLibraryGetKernel: {
        since: 12000,
        signature: unsafe extern "C" fn(
            pKernel: *mut abi::CUkernel, library: abi::CUlibrary, name: *const c_char,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, on: library, moves_ownership: false,
    },
    /// Unloads a library.
    cuLibraryUnload: {
        since: 12000,
        signature: unsafe extern "C" fn(library: abi::CUlibrary) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, on: library, moves_ownership: true, undoes: true,
    },
    /// Queues a run of the kernel `f` on a grid of blocks. `kernelParams` points to one pointer per
    /// argument, each to that argument's value. Returns before the kernel starts.
    cuLaunchKernel: {
        since: 4000,
        signature: unsafe extern "C" fn(
            f: abi::CUfunction, gridDimX: c_uint, gridDimY: c_uint, gridDimZ: c_uint,
            blockDimX: c_uint, blockDimY: c_uint, blockDimZ: c_uint, sharedMemBytes: c_uint,
            hStream: abi::CUstream, kernelParams: *mut *mut c_void, extra: *mut *mut c_void,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [LAUNCH_OUT_OF_RESOURCES], misuse: MISUSE,
        async_error: LATE, on: hStream, moves_ownership: true, refused_writes: nothing,
        dispatches: none,
        may_wait: true,
    },
    /// As `cuLaunchKernel`, with the grid, the stream and any attributes in `config`.
    cuLaunchKernelEx: {
        since: 11060,
        signature: unsafe extern "C" fn(
            config: *const abi::CUlaunchConfig, f: abi::CUfunction,
            kernelParams: *mut *mut c_void, extra: *mut *mut c_void,
        ) -> abi::CUresult,
        fails: { code: returned },
        environmental: [LAUNCH_OUT_OF_RESOURCES, COOPERATIVE_LAUNCH_TOO_LARGE], misuse: MISUSE,
        async_error: LATE, on: f, moves_ownership: true, refused_writes: nothing, may_wait: true,
    },
    /// As `cuLaunchKernel`, for a kernel whose blocks must all run at once.
    cuLaunchCooperativeKernel: {
        since: 9000,
        signature: unsafe extern "C" fn(
            f: abi::CUfunction, gridDimX: c_uint, gridDimY: c_uint, gridDimZ: c_uint,
            blockDimX: c_uint, blockDimY: c_uint, blockDimZ: c_uint, sharedMemBytes: c_uint,
            hStream: abi::CUstream, kernelParams: *mut *mut c_void,
        ) -> abi::CUresult,
        fails: { code: returned },
        environmental: [LAUNCH_OUT_OF_RESOURCES, COOPERATIVE_LAUNCH_TOO_LARGE], misuse: MISUSE,
        async_error: LATE, on: hStream, moves_ownership: true, refused_writes: nothing,
        dispatches: none,
        may_wait: true,
    },

    // Graphs.
    /// Starts capturing the stream: work queued on it is recorded into a graph, not run.
    cuStreamBeginCapture_v2: {
        c_name: "cuStreamBeginCapture", since: 10010,
        signature: unsafe extern "C" fn(
            hStream: abi::CUstream, mode: abi::CUstreamCaptureMode,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hStream, dispatches: none,
        moves_ownership: true,
    },
    /// Ends a capture and answers its graph. Destroyed with `cuGraphDestroy`.
    cuStreamEndCapture: {
        since: 10000,
        signature: unsafe extern "C" fn(
            hStream: abi::CUstream, phGraph: *mut abi::CUgraph,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hStream, dispatches: none,
        moves_ownership: true,
    },
    /// Makes a graph ready to launch. Destroyed with `cuGraphExecDestroy`.
    cuGraphInstantiateWithParams: {
        since: 12000,
        signature: unsafe extern "C" fn(
            phGraphExec: *mut abi::CUgraphExec, hGraph: abi::CUgraph,
            instantiateParams: *mut abi::CUDA_GRAPH_INSTANTIATE_PARAMS,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hGraph,
        moves_ownership: true,
    },
    /// Queues a run of an executable graph on the stream.
    cuGraphLaunch: {
        since: 10000,
        signature: unsafe extern "C" fn(
            hGraphExec: abi::CUgraphExec, hStream: abi::CUstream,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hStream, dispatches: none,
        moves_ownership: true, may_wait: true,
    },
    /// Makes an executable graph run `hGraph`'s work, where the two have the same shape.
    cuGraphExecUpdate_v2: {
        c_name: "cuGraphExecUpdate", since: 12000,
        signature: unsafe extern "C" fn(
            hGraphExec: abi::CUgraphExec, hGraph: abi::CUgraph,
            resultInfo: *mut abi::CUgraphExecUpdateResultInfo,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [GRAPH_EXEC_UPDATE_FAILURE], misuse: MISUSE,
        async_error: LATE, on: hGraphExec, moves_ownership: false, refused_writes: nothing,
    },
    /// Destroys an executable graph.
    cuGraphExecDestroy: {
        since: 10000,
        signature: unsafe extern "C" fn(hGraphExec: abi::CUgraphExec) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, on: hGraphExec, moves_ownership: true, undoes: true,
    },
    /// Destroys a graph.
    cuGraphDestroy: {
        since: 10000,
        signature: unsafe extern "C" fn(hGraph: abi::CUgraph) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, on: hGraph, moves_ownership: true, undoes: true,
    },

    // A share of the processors (green contexts).
    /// A resource of the device, of the given kind: all its multiprocessors, for `SM`.
    cuDeviceGetDevResource: {
        since: 12040,
        signature: unsafe extern "C" fn(
            device: abi::CUdevice, resource: *mut abi::CUdevResource,
            kind: abi::CUdevResourceType,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, on: device, moves_ownership: false,
    },
    /// Splits multiprocessors into `nbGroups` groups of at least `minCount` each, and what remains.
    cuDevSmResourceSplitByCount: {
        since: 12040,
        signature: unsafe extern "C" fn(
            result: *mut abi::CUdevResource, nbGroups: *mut c_uint,
            input: *const abi::CUdevResource, remaining: *mut abi::CUdevResource,
            useFlags: c_uint, minCount: c_uint,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, on: none, moves_ownership: false,
    },
    /// A description of `nbResources` resources, which a green context is made from.
    cuDevResourceGenerateDesc: {
        since: 12040,
        signature: unsafe extern "C" fn(
            phDesc: *mut abi::CUdevResourceDesc, resources: *mut abi::CUdevResource,
            nbResources: c_uint,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, on: none, moves_ownership: true,
    },
    /// Creates a green context: a share of the device's processors. Destroyed with
    /// `cuGreenCtxDestroy`.
    cuGreenCtxCreate: {
        since: 12040,
        signature: unsafe extern "C" fn(
            phCtx: *mut abi::CUgreenCtx, desc: abi::CUdevResourceDesc, dev: abi::CUdevice,
            flags: c_uint,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [OUT_OF_MEMORY, NOT_SUPPORTED], misuse: MISUSE,
        async_error: LATE, on: dev, moves_ownership: true, refused_writes: nothing,
    },
    /// Destroys a green context. Waits for its streams.
    cuGreenCtxDestroy: {
        since: 12040,
        signature: unsafe extern "C" fn(hCtx: abi::CUgreenCtx) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hCtx,
        moves_ownership: true, undoes: true, may_wait: true,
    },
    /// The green context as a context, to make current.
    cuCtxFromGreenCtx: {
        since: 12040,
        signature: unsafe extern "C" fn(
            pContext: *mut abi::CUcontext, hCtx: abi::CUgreenCtx,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, on: hCtx, moves_ownership: false,
    },

    // Memory and semaphores of another library.
    /// Imports memory another API allocated. On success the library owns the descriptor; a failed
    /// import may have closed it too (one of another kind was closed, observed).
    cuImportExternalMemory: {
        since: 10000,
        signature: unsafe extern "C" fn(
            extMem_out: *mut abi::CUexternalMemory,
            memHandleDesc: *const abi::CUDA_EXTERNAL_MEMORY_HANDLE_DESC,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [OPERATING_SYSTEM],
        observed: [{ code: UNKNOWN, seen: "a descriptor of another kind" }], misuse: MISUSE,
        async_error: LATE, on: none, moves_ownership: true, refused_writes: nothing,
        takes: { arg: memHandleDesc.handle, when: varies },
    },
    /// Maps a part of imported memory as device memory. Freed with `cuMemFree_v2`.
    cuExternalMemoryGetMappedBuffer: {
        since: 10000,
        signature: unsafe extern "C" fn(
            devPtr: *mut abi::CUdeviceptr, extMem: abi::CUexternalMemory,
            bufferDesc: *const abi::CUDA_EXTERNAL_MEMORY_BUFFER_DESC,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: extMem,
        moves_ownership: true,
    },
    /// Gives up imported memory. Its mapped buffers are freed first.
    cuDestroyExternalMemory: {
        since: 10000,
        signature: unsafe extern "C" fn(extMem: abi::CUexternalMemory) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: extMem,
        moves_ownership: true, undoes: true,
    },
    /// Imports a semaphore another API made. On success the library owns the descriptor.
    cuImportExternalSemaphore: {
        since: 10000,
        signature: unsafe extern "C" fn(
            extSem_out: *mut abi::CUexternalSemaphore,
            semHandleDesc: *const abi::CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC,
        ) -> abi::CUresult,
        fails: { code: returned }, environmental: [OPERATING_SYSTEM],
        observed: [{ code: UNKNOWN, seen: "a descriptor of another kind" }], misuse: MISUSE,
        async_error: LATE, on: none, moves_ownership: true, refused_writes: nothing,
        takes: { arg: semHandleDesc.handle, when: varies },
    },
    /// Queues signalling `numExtSems` semaphores, after the work before it.
    cuSignalExternalSemaphoresAsync: {
        since: 10000,
        signature: unsafe extern "C" fn(
            extSemArray: *const abi::CUexternalSemaphore,
            paramsArray: *const abi::CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS, numExtSems: c_uint,
            stream: abi::CUstream,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: stream, dispatches: none,
        moves_ownership: true, may_wait: true,
    },
    /// Queues a wait: the stream holds until the semaphores are signalled.
    cuWaitExternalSemaphoresAsync: {
        since: 10000,
        signature: unsafe extern "C" fn(
            extSemArray: *const abi::CUexternalSemaphore,
            paramsArray: *const abi::CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS, numExtSems: c_uint,
            stream: abi::CUstream,
        ) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: stream, dispatches: none,
        moves_ownership: true, may_wait: true,
    },
    /// Gives up an imported semaphore.
    cuDestroyExternalSemaphore: {
        since: 10000,
        signature: unsafe extern "C" fn(extSem: abi::CUexternalSemaphore) -> abi::CUresult,
        fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: extSem,
        moves_ownership: true, undoes: true,
    },
}
