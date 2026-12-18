//! NVIDIA's CUDA driver API, `libcuda.so.1`, for devlib: the library ([`Cuda`]), its functions
//! as world calls (one type and one method per C function, on [`Bound`]), its C types
//! ([`abi`]), and its owners: a device's primary context, counted ([`Context`]), made current
//! by a guard ([`Current`]); device memory made by pieces, one counted allocation mapped whole
//! and exported whole as a dma-buf ([`VmmAllocation`]); an event, counted ([`Event`]); the
//! stream's completion word, written after a barrier or not, and waited on ([`write_word`],
//! [`write_word_unordered`], [`wait_word`]); and a stream with the values handed to the
//! functions queued on it ([`Stream`]).
//!
//! A consumer declares the functions it calls as a table, and calls them as methods of what
//! `resolve` answers. Each is an ordinary call of the driver on a real machine, and a call a
//! test can count, label or refuse:
//!
//! ```no_run
//! use devlib::{LoadError, Version};
//! use devlib_cuda::abi;
//! use worldports::World;
//!
//! #[devlib::table(library = devlib_cuda::Cuda, requires("gpu:devices" = Version::number(3020)))]
//! struct Devices {
//!     cuInit: _,
//!     cuDeviceGet: _,
//!     cuDeviceTotalMem_v2: _,
//! }
//!
//! /// The first device's memory in bytes.
//! fn memory<W: World>(w: &W) -> Result<Result<usize, abi::CUresult>, LoadError> {
//!     let gpu = Devices::resolve(w)?;
//!     let (mut device, mut bytes) = (abi::CUdevice(0), 0);
//!     // SAFETY: `cuInit` takes 0, and each out argument is valid for its write.
//!     let total = unsafe { gpu.cuInit(0) }
//!         .ok()
//!         .and_then(|()| unsafe { gpu.cuDeviceGet(&raw mut device, 0) }.ok())
//!         .and_then(|()| unsafe { gpu.cuDeviceTotalMem_v2(&raw mut bytes, device) }.ok())
//!         .map(|()| bytes);
//!     Ok(total)
//! }
//! ```
//!
//! `resolve` never waits: while another thread of the same world binds the library or resolves
//! the same table, it answers [`LoadError::NotYet`](devlib::LoadError::NotYet), which says to
//! ask again and is no refusal. `resolve_by` waits, until a deadline on the world's clock.
//!
//! Every method is unsafe: the library checks little, and a stale handle or a wrong argument
//! list is undefined behaviour on the host or on the device. Memory and semaphores named in a
//! queued call live until the work is known to be over. No entry is called in a forked child.
//!
//! # A stream's host functions: a handler on the library's thread
//!
//! Two rows queue a function of the program's on a stream (`cuLaunchHostFunc`,
//! `cuStreamAddCallback`). The library calls it when the stream reaches it: once, on a
//! thread of its own, even after the stream is destroyed. What the function is handed must
//! live until then: it is **leased**.
//!
//! [`Stream`] owns a stream and holds that together. A call takes its value by value and
//! keeps it in a `'static` [`SharedLeases`](devlib::lease::SharedLeases); the library's
//! thread ends the lease and gives the value to the handler there. The handler runs
//! concurrently with the program, so it is `Fn + Sync + 'static`
//! ([`Concurrent<H>`](devlib::lease::Concurrent)), and it calls nothing of the library's.
//!
//! ```no_run
//! # use std::sync::LazyLock;
//! # use devlib::Binds;
//! # use devlib::lease::SharedLeases;
//! # use devlib_cuda::{Bound, Stream, abi};
//! # use devlib_cuda::{cuLaunchHostFunc, cuStreamCreate, cuStreamDestroy_v2, cuStreamSynchronize};
//! /// A strike and a price, to record once the device has computed it.
//! type Quote = (u32, f64);
//! static TABLE: LazyLock<SharedLeases<Quote, 8, abi::CUresult>> = LazyLock::new(SharedLeases::new);
//! static HANDLER: fn(Quote, abi::CUresult) = record;
//!
//! /// Runs on CUDA's thread.
//! fn record((strike, price): Quote, earlier_work: abi::CUresult) {
//!     println!("SPX {strike} call: {price} ({earlier_work:?})");
//! }
//!
//! # unsafe fn queue<W: worldports::World, L>(gpu: &Bound<W, L>) -> Result<(), Box<dyn std::error::Error>>
//! # where L: Binds<cuStreamCreate> + Binds<cuStreamDestroy_v2> + Binds<cuLaunchHostFunc>
//! #     + Binds<cuStreamSynchronize> {
//! // SAFETY: a context is current on this thread.
//! let mut stream = unsafe { Stream::new(gpu, 0, &TABLE, &HANDLER) }?;
//! // .. queue the kernel that prices it on `stream.as_raw()` ..
//! // SAFETY: as above.
//! unsafe { stream.host(gpu, (4500, 61.25)) }.map_err(|refused| refused.to_string())?;
//! // SAFETY: as above.
//! unsafe { stream.synchronize(gpu) }.ok()?; // a handler's panic resurfaces here
//! # Ok(())
//! # }
//! ```
//!
//! [`Stream::polled`] is the adapter for a program that wants nothing of its own on the
//! library's thread: the value waits in the table and [`Stream::next`] takes it.
//!
//! The handler must be shareable between threads, which a closure that mutates its captures
//! is not:
//!
//! ```compile_fail,E0277
//! use core::cell::Cell;
//! use devlib::lease::SharedLeases;
//! use devlib_cuda::{Bound, Stream, abi, cuStreamCreate as Create, cuStreamDestroy_v2 as Destroy};
//!
//! unsafe fn counted<W: worldports::World, L: devlib::Binds<Create> + devlib::Binds<Destroy>>(
//!     gpu: &Bound<W, L>,
//!     table: &'static SharedLeases<u32, 8, abi::CUresult>,
//!     seen: &'static Cell<u32>,
//! ) {
//!     let handler: &'static _ = Box::leak(Box::new(move |n: u32, _: abi::CUresult| seen.set(n)));
//!     let _ = unsafe { Stream::new(gpu, 0, table, handler) };
//! }
//! ```
//!
//! What a call lends crosses to the library's thread, so it is `Send`.
//!
//! ```compile_fail,E0277
//! use std::rc::Rc;
//! use devlib::Binds;
//! use devlib::lease::{Concurrent, SharedLeases};
//! use devlib_cuda::{Bound, Stream, abi::CUresult};
//! fn main() {}
//! #[allow(dead_code)]
//! fn case<W: worldports::World, L>(lib: &Bound<W, L>, table: &'static SharedLeases<Rc<u32>, 8, CUresult>)
//! where
//!     L: Binds<devlib_cuda::cuStreamCreate> + Binds<devlib_cuda::cuStreamDestroy_v2> + Binds<devlib_cuda::cuLaunchHostFunc>,
//! {
//!     static SEEN: fn(Rc<u32>, CUresult) = |_, _| ();
//!     // SAFETY: never compiled.
//!     let mut stream: Stream<W, Rc<u32>, Concurrent<_>, 8> = unsafe { Stream::new(lib, 0, table, &SEEN) }.unwrap();
//!     // SAFETY: never compiled.
//!     let _ = unsafe { stream.host(lib, Rc::new(1)) };
//! }
//! ```
//!
//! The handler runs concurrently with the program, so it is `Sync`.
//!
//! ```compile_fail,E0277
//! use core::cell::Cell;
//! use devlib::Binds;
//! use devlib::lease::{Concurrent, SharedLeases};
//! use devlib_cuda::{Bound, Stream, abi::CUresult};
//! struct Counts(Cell<u32>);
//! fn main() {}
//! #[allow(dead_code)]
//! fn case<W: worldports::World, L>(lib: &Bound<W, L>, table: &'static SharedLeases<u32, 8, CUresult>, counts: &'static Counts)
//! where
//!     L: Binds<devlib_cuda::cuStreamCreate> + Binds<devlib_cuda::cuStreamDestroy_v2>,
//! {
//!     let handler: &'static _ = Box::leak(Box::new(move |_: u32, _: CUresult| counts.0.set(1)));
//!     // SAFETY: never compiled.
//!     let _: Stream<W, u32, Concurrent<_>, 8> = unsafe { Stream::new(lib, 0, table, handler) }.unwrap();
//! }
//! ```
//!
//! A context made current is current on the thread that pushed it, which pops it: the guard
//! stays on that thread.
//!
//! ```compile_fail,E0277
//! fn sent<W: worldports::World + Send + Sync>(ctx: &devlib_cuda::Context<W>) {
//!     let current = ctx.current().expect("pushed");
//!     std::thread::scope(|s| {
//!         s.spawn(move || drop(current));
//!     });
//! }
//! ```
//!
//! # A kernel's fault
//!
//! A fault in device code (`ILLEGAL_ADDRESS`, 700) is sticky and process-wide, as measured on
//! the A1000: it is silent for up to about 286 ms while faulted lanes keep writing, then every
//! call of every stream and context of the process answers 700, the release calls included,
//! and no new context can be made. Host functions and stream words queued behind it never
//! run. So an owner whose undo meets 700 counts its object leaked, and its memory stays
//! mapped until the process exits; the only recovery is a new process.
//!
//! # Platform
//!
//! x86-64 Linux only: the types of [`abi`] are laid out as `cuda.h` 12.4 lays them out
//! there, which the crate's tests check against the installed headers. Building for another
//! target is a compile error, until its layouts are checked the same way.

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!(
    "devlib-cuda speaks the CUDA driver's ABI as x86-64 Linux lays it out: another target needs its own layouts checked first"
);

pub mod abi;
mod catalogue;
pub mod codes;
mod context;
mod error;
mod event;
mod external;
mod facts;
mod library;
mod semaphore;
mod stream;
mod vmm;

pub use catalogue::{
    Always, Bound, Labelled, cuCtxCreate_v2, cuCtxDestroy_v2, cuCtxEnablePeerAccess,
    cuCtxFromGreenCtx, cuCtxGetCurrent, cuCtxGetDevice, cuCtxGetStreamPriorityRange,
    cuCtxPopCurrent_v2, cuCtxPushCurrent_v2, cuCtxSetCurrent, cuCtxSynchronize,
    cuDestroyExternalMemory, cuDestroyExternalSemaphore, cuDevResourceGenerateDesc,
    cuDevSmResourceSplitByCount, cuDeviceCanAccessPeer, cuDeviceGet, cuDeviceGetAttribute,
    cuDeviceGetByPCIBusId, cuDeviceGetCount, cuDeviceGetDevResource, cuDeviceGetName,
    cuDeviceGetPCIBusId, cuDeviceGetUuid_v2, cuDevicePrimaryCtxGetState,
    cuDevicePrimaryCtxRelease_v2, cuDevicePrimaryCtxReset_v2, cuDevicePrimaryCtxRetain,
    cuDevicePrimaryCtxSetFlags_v2, cuDeviceTotalMem_v2, cuEventCreate, cuEventDestroy_v2,
    cuEventElapsedTime, cuEventQuery, cuEventRecord, cuEventSynchronize,
    cuExternalMemoryGetMappedBuffer, cuFlushGPUDirectRDMAWrites, cuGetErrorName, cuGetErrorString,
    cuGraphDestroy, cuGraphExecDestroy, cuGraphExecUpdate_v2, cuGraphInstantiateWithParams,
    cuGraphLaunch, cuGreenCtxCreate, cuGreenCtxDestroy, cuImportExternalMemory,
    cuImportExternalSemaphore, cuInit, cuLaunchCooperativeKernel, cuLaunchHostFunc, cuLaunchKernel,
    cuLaunchKernelEx, cuLibraryGetKernel, cuLibraryLoadData, cuLibraryUnload, cuMemAddressFree,
    cuMemAddressReserve, cuMemAdvise_v2, cuMemAlloc_v2, cuMemAllocManaged, cuMemCreate,
    cuMemExportToShareableHandle, cuMemFree_v2, cuMemFreeHost, cuMemGetAllocationGranularity,
    cuMemGetAllocationPropertiesFromHandle, cuMemGetHandleForAddressRange, cuMemGetInfo_v2,
    cuMemHostAlloc, cuMemHostGetDevicePointer_v2, cuMemHostGetFlags, cuMemHostRegister_v2,
    cuMemHostUnregister, cuMemImportFromShareableHandle, cuMemMap, cuMemPrefetchAsync_v2,
    cuMemRelease, cuMemRetainAllocationHandle, cuMemSetAccess, cuMemUnmap, cuMemcpyAsync,
    cuMemcpyDtoD_v2, cuMemcpyDtoH_v2, cuMemcpyDtoHAsync_v2, cuMemcpyHtoD_v2, cuMemcpyHtoDAsync_v2,
    cuMemsetD8Async, cuModuleGetFunction, cuModuleGetGlobal_v2, cuModuleLoadData,
    cuModuleLoadDataEx, cuModuleUnload, cuPointerGetAttribute, cuSignalExternalSemaphoresAsync,
    cuStreamAddCallback, cuStreamBatchMemOp_v2, cuStreamBeginCapture_v2, cuStreamCreate,
    cuStreamCreateWithPriority, cuStreamDestroy_v2, cuStreamEndCapture, cuStreamQuery,
    cuStreamSynchronize, cuStreamWaitEvent, cuStreamWaitValue32_v2, cuStreamWaitValue64_v2,
    cuStreamWriteValue32_v2, cuStreamWriteValue64_v2, cuWaitExternalSemaphoresAsync,
};
pub use context::{Context, Current, Uuid};
pub use error::{CallError, CreateError, CreateRefusal, DestroyError, NotEnded};
pub use event::{Event, wait_word, write_word, write_word_unordered};
pub use external::{ExternalMemory, ExternalSpec, MappedBuffer};
pub use facts::{Facts, WritesOrdering};
pub use library::{Cuda, ProcAddress, status};
pub use semaphore::{ExternalSemaphore, SemaphoreSpec};
pub use stream::{Stream, StreamError};
pub use vmm::{ExportError, Location, Shareable, VmmAllocation, VmmSpec};
