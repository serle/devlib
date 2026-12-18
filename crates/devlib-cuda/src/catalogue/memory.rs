//! The first part of the catalogue: the library and its devices, contexts, and memory of
//! every kind. The macro here opens the one `catalogue!` block, and the rest of the rows are
//! handed to it.

/// Writes the family's catalogue: the rows below, then the rows it is given.
macro_rules! catalogue_with {
    ($($rest:tt)*) => {
        devlib::catalogue! {
            // SAFETY: every signature is the one NVIDIA's manual gives for the exact symbol its
            // row names, each type is laid out as `crate::abi` has it, which the `abi` test
            // compares with the installed header, and every `since` is the first version at
            // which the getter answers that symbol for the row's name.
            unsafe library: Cuda,
            file: "libcuda.so.1",
            codes: crate::codes,
            dispatchers: {
                // A function queued on a stream runs on a thread of the library's, when the
                // stream reaches it: after the stream's destroy too, which runs what is
                // queued. Nothing of the library's may be called inside one.
                Stream: {
                    handle: abi::CUstream, delivery: concurrent, thread: library,
                    at_destroy: later, inside: [],
                },
            },
            code_lists: {
                // What a wrong call is answered.
                MISUSE: [INVALID_VALUE, INVALID_CONTEXT, INVALID_HANDLE],
                // The errors of earlier work: a kernel crashed, and whatever is called next
                // says so.
                LATE: [
                    ECC_UNCORRECTABLE, NVLINK_UNCORRECTABLE, ILLEGAL_ADDRESS, LAUNCH_TIMEOUT,
                    ASSERT, HARDWARE_STACK_ERROR, ILLEGAL_INSTRUCTION, MISALIGNED_ADDRESS,
                    INVALID_ADDRESS_SPACE, INVALID_PC, LAUNCH_FAILED,
                ],
            },
            functions: {
                // The library and its devices.
                /// The C name of `error`, a string the library owns, through `pStr`.
                cuGetErrorName: {
                    since: 6000,
                    signature: unsafe extern "C" fn(
                        error: abi::CUresult, pStr: *mut *const c_char,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: none, moves_ownership: false,
                },
                /// A sentence describing `error`, a string the library owns, through `pStr`.
                cuGetErrorString: {
                    since: 6000,
                    signature: unsafe extern "C" fn(
                        error: abi::CUresult, pStr: *mut *const c_char,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: none, moves_ownership: false,
                },
                /// Starts the library for the process. `Flags` is 0. Every call but the getter and the version
                /// needs it first.
                cuInit: {
                    since: 2000,
                    signature: unsafe extern "C" fn(Flags: c_uint) -> abi::CUresult,
                    fails: { code: returned }, environmental: [NO_DEVICE], misuse: MISUSE, on: none,
                    moves_ownership: false,
                },
                /// How many devices the driver can use.
                cuDeviceGetCount: {
                    since: 2000,
                    signature: unsafe extern "C" fn(count: *mut c_int) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: none, moves_ownership: false,
                },
                /// The device of number `ordinal`, from 0.
                cuDeviceGet: {
                    since: 2000,
                    signature: unsafe extern "C" fn(
                        device: *mut abi::CUdevice, ordinal: c_int,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: none, moves_ownership: false,
                },
                /// The device's name, as a C string of at most `len` bytes, cut short to fit.
                cuDeviceGetName: {
                    since: 2000,
                    signature: unsafe extern "C" fn(
                        name: *mut c_char, len: c_int, dev: abi::CUdevice,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: dev, moves_ownership: false,
                },
                /// The device at the PCI address `pciBusId`, written `domain:bus:device.function`.
                cuDeviceGetByPCIBusId: {
                    since: 4010,
                    signature: unsafe extern "C" fn(
                        dev: *mut abi::CUdevice, pciBusId: *const c_char,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: none, moves_ownership: false,
                },
                /// The device's PCI address, as a C string of at most `len` bytes.
                cuDeviceGetPCIBusId: {
                    since: 4010,
                    signature: unsafe extern "C" fn(
                        pciBusId: *mut c_char, len: c_int, dev: abi::CUdevice,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: dev, moves_ownership: false,
                },
                /// The device's 16-byte identifier.
                cuDeviceGetUuid_v2: {
                    c_name: "cuDeviceGetUuid", since: 11040,
                    signature: unsafe extern "C" fn(
                        uuid: *mut abi::CUuuid, dev: abi::CUdevice,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: dev, moves_ownership: false,
                },
                /// One fact about the device, as a number.
                cuDeviceGetAttribute: {
                    since: 2000,
                    signature: unsafe extern "C" fn(
                        pi: *mut c_int, attrib: abi::CUdevice_attribute, dev: abi::CUdevice,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: dev, moves_ownership: false,
                },
                /// The device's memory in bytes.
                cuDeviceTotalMem_v2: {
                    c_name: "cuDeviceTotalMem", since: 3020,
                    signature: unsafe extern "C" fn(bytes: *mut usize, dev: abi::CUdevice) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: dev, moves_ownership: false,
                },
                /// Whether `dev`'s contexts can read `peerDev`'s memory: 1 or 0.
                cuDeviceCanAccessPeer: {
                    since: 4000,
                    signature: unsafe extern "C" fn(
                        canAccessPeer: *mut c_int, dev: abi::CUdevice, peerDev: abi::CUdevice,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: dev, moves_ownership: false,
                },

                // Contexts.
                /// The device's primary context, created if this is its first holder. Released once, with
                /// `cuDevicePrimaryCtxRelease_v2`.
                cuDevicePrimaryCtxRetain: {
                    since: 7000,
                    signature: unsafe extern "C" fn(
                        pctx: *mut abi::CUcontext, dev: abi::CUdevice,
                    ) -> abi::CUresult,
                    fails: { code: returned }, environmental: [OUT_OF_MEMORY], misuse: MISUSE,
                    async_error: LATE, on: dev, moves_ownership: true, refused_writes: nothing,
                },
                /// Gives back one hold on the device's primary context. The last one destroys it, which waits
                /// for its streams.
                cuDevicePrimaryCtxRelease_v2: {
                    c_name: "cuDevicePrimaryCtxRelease", since: 11000,
                    signature: unsafe extern "C" fn(dev: abi::CUdevice) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: dev, moves_ownership: true, undoes: true,
                    may_wait: true,
                },
                /// Sets the flags the device's primary context is next created with.
                cuDevicePrimaryCtxSetFlags_v2: {
                    c_name: "cuDevicePrimaryCtxSetFlags", since: 11000,
                    signature: unsafe extern "C" fn(dev: abi::CUdevice, flags: c_uint) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: dev, moves_ownership: false,
                },
                /// The primary context's flags, and whether it exists.
                cuDevicePrimaryCtxGetState: {
                    since: 7000,
                    signature: unsafe extern "C" fn(
                        dev: abi::CUdevice, flags: *mut c_uint, active: *mut c_int,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: dev, moves_ownership: false,
                },
                /// Destroys the primary context's contents whoever holds it. Waits for its streams.
                cuDevicePrimaryCtxReset_v2: {
                    c_name: "cuDevicePrimaryCtxReset", since: 11000,
                    signature: unsafe extern "C" fn(dev: abi::CUdevice) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: dev, moves_ownership: true, undoes: true,
                    may_wait: true,
                },
                /// Creates a context on the device and makes it current on the thread. Destroyed once, with
                /// `cuCtxDestroy_v2`.
                cuCtxCreate_v2: {
                    c_name: "cuCtxCreate", since: 3020,
                    signature: unsafe extern "C" fn(
                        pctx: *mut abi::CUcontext, flags: c_uint, dev: abi::CUdevice,
                    ) -> abi::CUresult,
                    fails: { code: returned }, environmental: [OUT_OF_MEMORY], misuse: MISUSE,
                    async_error: LATE, on: dev, moves_ownership: true, refused_writes: nothing,
                },
                /// Destroys a context, with everything made in it. Waits for its streams and their callbacks.
                cuCtxDestroy_v2: {
                    c_name: "cuCtxDestroy", since: 4000,
                    signature: unsafe extern "C" fn(ctx: abi::CUcontext) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: ctx, moves_ownership: true, undoes: true,
                    may_wait: true,
                },
                /// Makes `ctx` the thread's current context; null for none.
                cuCtxSetCurrent: {
                    since: 4000,
                    signature: unsafe extern "C" fn(ctx: abi::CUcontext) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: ctx, moves_ownership: false,
                },
                /// The thread's current context, or null.
                cuCtxGetCurrent: {
                    since: 4000,
                    signature: unsafe extern "C" fn(pctx: *mut abi::CUcontext) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: none, moves_ownership: false,
                },
                /// Pushes `ctx` onto the thread's stack of contexts, making it current.
                cuCtxPushCurrent_v2: {
                    c_name: "cuCtxPushCurrent", since: 4000,
                    signature: unsafe extern "C" fn(ctx: abi::CUcontext) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: ctx, moves_ownership: true,
                },
                /// Pops the thread's current context, and answers it.
                cuCtxPopCurrent_v2: {
                    c_name: "cuCtxPopCurrent", since: 4000,
                    signature: unsafe extern "C" fn(pctx: *mut abi::CUcontext) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: none, moves_ownership: true, undoes: true,
                },
                /// The current context's device.
                cuCtxGetDevice: {
                    since: 2000,
                    signature: unsafe extern "C" fn(device: *mut abi::CUdevice) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: none, moves_ownership: false,
                },
                /// The least and the greatest stream priority. A lower number is a higher priority.
                cuCtxGetStreamPriorityRange: {
                    since: 5050,
                    signature: unsafe extern "C" fn(
                        leastPriority: *mut c_int, greatestPriority: *mut c_int,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: none,
                    moves_ownership: false,
                },
                /// Waits until every stream of the current context is empty.
                cuCtxSynchronize: {
                    since: 2000,
                    signature: unsafe extern "C" fn() -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: none,
                    moves_ownership: false, may_wait: true,
                },
                /// Lets the current context read and write `peerContext`'s memory.
                cuCtxEnablePeerAccess: {
                    since: 4000,
                    signature: unsafe extern "C" fn(
                        peerContext: abi::CUcontext, Flags: c_uint,
                    ) -> abi::CUresult,
                    fails: { code: returned }, environmental: [PEER_ACCESS_UNSUPPORTED],
                    misuse: MISUSE, async_error: LATE, on: peerContext, moves_ownership: true,
                },

                // Device memory, managed memory.
                /// Allocates `bytesize` bytes of device memory. Freed once, with `cuMemFree_v2`.
                ///
                /// A refused call stores zero in `dptr`, as driver 580 does where it refuses a request
                /// itself: the crate's `context` test asks for no bytes and reads the argument back,
                /// there and for `cuMemAllocManaged` and `cuMemHostAlloc`.
                cuMemAlloc_v2: {
                    c_name: "cuMemAlloc", since: 3020,
                    signature: unsafe extern "C" fn(
                        dptr: *mut abi::CUdeviceptr, bytesize: usize,
                    ) -> abi::CUresult,
                    fails: { code: returned }, environmental: [OUT_OF_MEMORY], misuse: MISUSE,
                    async_error: LATE, on: none, moves_ownership: true,
                    refused_writes: { dptr: zero },
                },
                /// Frees device memory. Waits for every stream of the context.
                cuMemFree_v2: {
                    c_name: "cuMemFree", since: 3020,
                    signature: unsafe extern "C" fn(dptr: abi::CUdeviceptr) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: dptr,
                    moves_ownership: true, undoes: true, may_wait: true,
                },
                /// The device's free and total memory in bytes.
                cuMemGetInfo_v2: {
                    c_name: "cuMemGetInfo", since: 3020,
                    signature: unsafe extern "C" fn(free: *mut usize, total: *mut usize) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: none,
                    moves_ownership: false,
                },
                /// Allocates memory the host and the device both address, moved between them on use. Freed with
                /// `cuMemFree_v2`.
                cuMemAllocManaged: {
                    since: 6000,
                    signature: unsafe extern "C" fn(
                        dptr: *mut abi::CUdeviceptr, bytesize: usize, flags: c_uint,
                    ) -> abi::CUresult,
                    fails: { code: returned }, environmental: [OUT_OF_MEMORY], misuse: MISUSE,
                    async_error: LATE, on: none, moves_ownership: true,
                    refused_writes: { dptr: zero },
                },
                /// Says how a range of managed memory will be used.
                cuMemAdvise_v2: {
                    c_name: "cuMemAdvise", since: 12020,
                    signature: unsafe extern "C" fn(
                        devPtr: abi::CUdeviceptr, count: usize, advice: abi::CUmem_advise,
                        location: abi::CUmemLocation,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: devPtr,
                    moves_ownership: false,
                },
                /// Queues moving a range of managed memory to `location`.
                cuMemPrefetchAsync_v2: {
                    c_name: "cuMemPrefetchAsync", since: 12020,
                    signature: unsafe extern "C" fn(
                        devPtr: abi::CUdeviceptr, count: usize, location: abi::CUmemLocation, flags: c_uint,
                        hStream: abi::CUstream,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hStream,
                    dispatches: none,
                    moves_ownership: true, may_wait: true,
                },
                /// One fact about an address, stored through `data` in the type the attribute has.
                cuPointerGetAttribute: {
                    since: 4000,
                    signature: unsafe extern "C" fn(
                        data: *mut c_void, attribute: abi::CUpointer_attribute, ptr: abi::CUdeviceptr,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: ptr, moves_ownership: false,
                },

                // Host memory.
                /// Allocates pinned host memory. With `DEVICEMAP`, the device addresses it too. Freed once,
                /// with `cuMemFreeHost`.
                cuMemHostAlloc: {
                    since: 2020,
                    signature: unsafe extern "C" fn(
                        pp: *mut *mut c_void, bytesize: usize, Flags: c_uint,
                    ) -> abi::CUresult,
                    fails: { code: returned }, environmental: [OUT_OF_MEMORY], misuse: MISUSE,
                    async_error: LATE, on: none, moves_ownership: true,
                    refused_writes: { pp: zero },
                },
                /// Frees memory of `cuMemHostAlloc`. Waits for every stream of the context.
                cuMemFreeHost: {
                    since: 2000,
                    signature: unsafe extern "C" fn(p: *mut c_void) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: p,
                    moves_ownership: true, undoes: true, may_wait: true,
                },
                /// Pins `bytesize` bytes of the program's own memory at `p`, and with `DEVICEMAP` maps them for
                /// the device. Undone once, with `cuMemHostUnregister`.
                cuMemHostRegister_v2: {
                    c_name: "cuMemHostRegister", since: 6050,
                    signature: unsafe extern "C" fn(
                        p: *mut c_void, bytesize: usize, Flags: c_uint,
                    ) -> abi::CUresult,
                    fails: { code: returned }, environmental: [OUT_OF_MEMORY], misuse: MISUSE,
                    async_error: LATE, on: p, moves_ownership: true,
                },
                /// Undoes a registration. Waits for every stream of the context.
                cuMemHostUnregister: {
                    since: 4000,
                    signature: unsafe extern "C" fn(p: *mut c_void) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: p,
                    moves_ownership: true, undoes: true, may_wait: true,
                },
                /// The flags host memory from `cuMemHostAlloc` was allocated with, stored through `pFlags`.
                /// Memory registered with `cuMemHostRegister`, or not pinned at all, is refused.
                cuMemHostGetFlags: {
                    since: 2030,
                    signature: unsafe extern "C" fn(pFlags: *mut c_uint, p: *mut c_void) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: p,
                    moves_ownership: false,
                },
                /// Where the device addresses host memory that was allocated or registered with `DEVICEMAP`.
                cuMemHostGetDevicePointer_v2: {
                    c_name: "cuMemHostGetDevicePointer", since: 3020,
                    signature: unsafe extern "C" fn(
                        pdptr: *mut abi::CUdeviceptr, p: *mut c_void, Flags: c_uint,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: p,
                    moves_ownership: false,
                },

                // Memory by pieces: address ranges, allocations, and what is shared with others.
                /// The size allocations of these properties come in multiples of.
                cuMemGetAllocationGranularity: {
                    since: 10020,
                    signature: unsafe extern "C" fn(
                        granularity: *mut usize, prop: *const abi::CUmemAllocationProp,
                        option: abi::CUmemAllocationGranularity_flags,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: none, moves_ownership: false,
                },
                /// Reserves a range of device addresses with nothing behind it. Given back with
                /// `cuMemAddressFree`.
                cuMemAddressReserve: {
                    since: 10020,
                    signature: unsafe extern "C" fn(
                        ptr: *mut abi::CUdeviceptr, size: usize, alignment: usize, addr: abi::CUdeviceptr,
                        flags: c_ulonglong,
                    ) -> abi::CUresult,
                    fails: { code: returned }, environmental: [OUT_OF_MEMORY], misuse: MISUSE,
                    on: none, moves_ownership: true, refused_writes: nothing,
                },
                /// Gives back a reserved range. Nothing may be mapped in it.
                cuMemAddressFree: {
                    since: 10020,
                    signature: unsafe extern "C" fn(ptr: abi::CUdeviceptr, size: usize) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: ptr, moves_ownership: true, undoes: true,
                },
                /// Allocates device memory not yet mapped at any address. Released with `cuMemRelease`.
                cuMemCreate: {
                    since: 10020,
                    signature: unsafe extern "C" fn(
                        handle: *mut abi::CUmemGenericAllocationHandle, size: usize,
                        prop: *const abi::CUmemAllocationProp, flags: c_ulonglong,
                    ) -> abi::CUresult,
                    fails: { code: returned }, environmental: [OUT_OF_MEMORY], misuse: MISUSE,
                    on: none, moves_ownership: true, refused_writes: nothing,
                },
                /// Releases an allocation. Its memory is freed once it is also unmapped everywhere.
                cuMemRelease: {
                    since: 10020,
                    signature: unsafe extern "C" fn(
                        handle: abi::CUmemGenericAllocationHandle,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: handle, moves_ownership: true, undoes: true,
                },
                /// Maps `size` bytes of an allocation, from `offset`, at a reserved address. No device may use
                /// it until `cuMemSetAccess`.
                cuMemMap: {
                    since: 10020,
                    signature: unsafe extern "C" fn(
                        ptr: abi::CUdeviceptr, size: usize, offset: usize,
                        handle: abi::CUmemGenericAllocationHandle, flags: c_ulonglong,
                    ) -> abi::CUresult,
                    fails: { code: returned }, environmental: [OUT_OF_MEMORY], misuse: MISUSE,
                    on: ptr, moves_ownership: true,
                },
                /// Unmaps a range. It waits for nothing: a kernel still using the range reads freed memory.
                cuMemUnmap: {
                    since: 10020,
                    signature: unsafe extern "C" fn(ptr: abi::CUdeviceptr, size: usize) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: ptr, moves_ownership: true, undoes: true,
                },
                /// Says what each of `count` locations may do with a mapped range.
                cuMemSetAccess: {
                    since: 10020,
                    signature: unsafe extern "C" fn(
                        ptr: abi::CUdeviceptr, size: usize, desc: *const abi::CUmemAccessDesc, count: usize,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: ptr, moves_ownership: false,
                },
                /// Exports an allocation as a handle another process can import: for a file descriptor, an
                /// `int` stored through `shareableHandle`, which the program closes.
                cuMemExportToShareableHandle: {
                    since: 10020,
                    signature: unsafe extern "C" fn(
                        shareableHandle: *mut c_void, handle: abi::CUmemGenericAllocationHandle,
                        handleType: abi::CUmemAllocationHandleType, flags: c_ulonglong,
                    ) -> abi::CUresult,
                    fails: { code: returned }, environmental: [NOT_SUPPORTED], misuse: MISUSE,
                    on: handle, moves_ownership: true, refused_writes: nothing,
                },
                /// Imports an allocation another process exported. The descriptor stays the
                /// program's, open, after success and failure alike (probed on the A1000).
                cuMemImportFromShareableHandle: {
                    since: 10020,
                    signature: unsafe extern "C" fn(
                        handle: *mut abi::CUmemGenericAllocationHandle, osHandle: *mut c_void,
                        shHandleType: abi::CUmemAllocationHandleType,
                    ) -> abi::CUresult,
                    fails: { code: returned }, environmental: [NOT_SUPPORTED],
                    observed: [{ code: UNKNOWN, seen: "a descriptor that is no allocation's export" }],
                    misuse: MISUSE, on: none, moves_ownership: true, refused_writes: nothing,
                    takes: { arg: osHandle, when: never },
                },
                /// The allocation mapped at `addr`, with one more hold on it: released with `cuMemRelease`.
                cuMemRetainAllocationHandle: {
                    since: 11000,
                    signature: unsafe extern "C" fn(
                        handle: *mut abi::CUmemGenericAllocationHandle, addr: *mut c_void,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: addr, moves_ownership: true,
                },
                /// The properties an allocation was created with.
                cuMemGetAllocationPropertiesFromHandle: {
                    since: 10020,
                    signature: unsafe extern "C" fn(
                        prop: *mut abi::CUmemAllocationProp, handle: abi::CUmemGenericAllocationHandle,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, on: handle, moves_ownership: false,
                },
                /// Exports a mapped range as a dma-buf, an `int` stored through `handle`, which the program
                /// closes.
                cuMemGetHandleForAddressRange: {
                    since: 11070,
                    signature: unsafe extern "C" fn(
                        handle: *mut c_void, dptr: abi::CUdeviceptr, size: usize,
                        handleType: abi::CUmemRangeHandleType, flags: c_ulonglong,
                    ) -> abi::CUresult,
                    fails: { code: returned }, environmental: [NOT_SUPPORTED], misuse: MISUSE,
                    async_error: LATE, on: dptr, moves_ownership: true, refused_writes: nothing,
                },
                /// Waits until a network card's writes to the device's memory are visible to it.
                cuFlushGPUDirectRDMAWrites: {
                    since: 11030,
                    signature: unsafe extern "C" fn(
                        target: abi::CUflushGPUDirectRDMAWritesTarget,
                        scope: abi::CUflushGPUDirectRDMAWritesScope,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: none,
                    moves_ownership: false,
                },

                // Copies and fills.
                /// Queues a copy from host memory to the device. The host memory must be pinned, and live until
                /// the copy has run.
                cuMemcpyHtoDAsync_v2: {
                    c_name: "cuMemcpyHtoDAsync", since: 3020,
                    signature: unsafe extern "C" fn(
                        dstDevice: abi::CUdeviceptr, srcHost: *const c_void, ByteCount: usize,
                        hStream: abi::CUstream,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hStream,
                    dispatches: none,
                    moves_ownership: true, may_wait: true,
                },
                /// Queues a copy from the device to host memory. To memory that is not pinned it waits for the
                /// stream instead.
                cuMemcpyDtoHAsync_v2: {
                    c_name: "cuMemcpyDtoHAsync", since: 3020,
                    signature: unsafe extern "C" fn(
                        dstHost: *mut c_void, srcDevice: abi::CUdeviceptr, ByteCount: usize,
                        hStream: abi::CUstream,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hStream,
                    dispatches: none,
                    moves_ownership: true, may_wait: true,
                },
                /// Queues a copy between two addresses of the unified address space.
                cuMemcpyAsync: {
                    since: 4000,
                    signature: unsafe extern "C" fn(
                        dst: abi::CUdeviceptr, src: abi::CUdeviceptr, ByteCount: usize,
                        hStream: abi::CUstream,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hStream,
                    dispatches: none,
                    moves_ownership: true, may_wait: true,
                },
                /// Copies host memory to the device. From memory that is not pinned it returns once the
                /// source may be reused, which may be before the copy has reached the device; from
                /// pinned memory, once the copy is done.
                cuMemcpyHtoD_v2: {
                    c_name: "cuMemcpyHtoD", since: 3020,
                    signature: unsafe extern "C" fn(
                        dstDevice: abi::CUdeviceptr, srcHost: *const c_void, ByteCount: usize,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: dstDevice,
                    moves_ownership: false, may_wait: true,
                },
                /// Copies between two places of device memory. It may return before the copy is
                /// done: work queued after it on the null stream sees it done.
                cuMemcpyDtoD_v2: {
                    c_name: "cuMemcpyDtoD", since: 3020,
                    signature: unsafe extern "C" fn(
                        dstDevice: abi::CUdeviceptr, srcDevice: abi::CUdeviceptr, ByteCount: usize,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: dstDevice,
                    moves_ownership: false, may_wait: true,
                },
                /// Copies from the device to host memory, and returns when it is done.
                cuMemcpyDtoH_v2: {
                    c_name: "cuMemcpyDtoH", since: 3020,
                    signature: unsafe extern "C" fn(
                        dstHost: *mut c_void, srcDevice: abi::CUdeviceptr, ByteCount: usize,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: srcDevice,
                    moves_ownership: false, may_wait: true,
                },
                /// Queues filling `N` bytes of device memory with `uc`.
                cuMemsetD8Async: {
                    since: 3020,
                    signature: unsafe extern "C" fn(
                        dstDevice: abi::CUdeviceptr, uc: c_uchar, N: usize, hStream: abi::CUstream,
                    ) -> abi::CUresult,
                    fails: { code: returned }, misuse: MISUSE, async_error: LATE, on: hStream,
                    dispatches: none,
                    moves_ownership: true, may_wait: true,
                },

                $($rest)*
            },
        }
    };
}
