//! What the library hands out: a pointer to a type of its own per kind of object, so that an
//! event is never passed where a stream goes, and the device's number as a type of its own.

use core::ffi::{c_int, c_ulonglong, c_void};

use worldports::Handle;

use super::CUresult;

devlib::abi! {
    /// A function of the program that a stream calls when it reaches it, on a thread of the
    /// library's. It must not unwind and must not call the library.
    pub type CUhostFn = Option<unsafe extern "C" fn(userData: *mut c_void)>;

    /// As [`CUhostFn`], and told the stream and whether the work before it failed: it runs even
    /// after a kernel crashed.
    pub type CUstreamCallback =
        Option<unsafe extern "C" fn(hStream: CUstream, status: CUresult, userData: *mut c_void)>;

    /// A device, by the number `cuDeviceGet` answers for it. 0 is a device.
    #[abi(c = "CUdevice")]
    #[repr(transparent)]
    pub struct CUdevice(pub c_int);

    impl CUdevice {
        /// The host's processor, where a call takes a device or the host.
        #[abi(c = "CU_DEVICE_CPU")]
        pub const CPU: Self = Self(-1);
        /// No device.
        #[abi(c = "CU_DEVICE_INVALID")]
        pub const INVALID: Self = Self(-2);
    }

    /// One program's state on one device: what [`CUcontext`] points to.
    #[abi(c = "struct CUctx_st", opaque)]
    pub struct CUctx_st;

    /// A queue of work that runs in order: what [`CUstream`] points to.
    #[abi(c = "struct CUstream_st", opaque)]
    pub struct CUstream_st;

    /// A marker in a stream: what [`CUevent`] points to.
    #[abi(c = "struct CUevent_st", opaque)]
    pub struct CUevent_st;

    /// A loaded file of kernels: what [`CUmodule`] points to.
    #[abi(c = "struct CUmod_st", opaque)]
    pub struct CUmod_st;

    /// A kernel of a module: what [`CUfunction`] points to.
    #[abi(c = "struct CUfunc_st", opaque)]
    pub struct CUfunc_st;

    /// A file of kernels loaded without a context: what [`CUlibrary`] points to.
    #[abi(c = "struct CUlib_st", opaque)]
    pub struct CUlib_st;

    /// A kernel of a library: what [`CUkernel`] points to.
    #[abi(c = "struct CUkern_st", opaque)]
    pub struct CUkern_st;

    /// Captured work: what [`CUgraph`] points to.
    #[abi(c = "struct CUgraph_st", opaque)]
    pub struct CUgraph_st;

    /// One piece of a graph's work: what [`CUgraphNode`] points to.
    #[abi(c = "struct CUgraphNode_st", opaque)]
    pub struct CUgraphNode_st;

    /// A graph made ready to launch: what [`CUgraphExec`] points to.
    #[abi(c = "struct CUgraphExec_st", opaque)]
    pub struct CUgraphExec_st;

    /// A share of a device's processors with a context of its own: what [`CUgreenCtx`] points
    /// to.
    #[abi(c = "struct CUgreenCtx_st", opaque)]
    pub struct CUgreenCtx_st;

    /// A description of such a share: what [`CUdevResourceDesc`] points to.
    #[abi(c = "struct CUdevResourceDesc_st", opaque)]
    pub struct CUdevResourceDesc_st;

    /// Memory another library allocated: what [`CUexternalMemory`] points to.
    #[abi(c = "struct CUextMemory_st", opaque)]
    pub struct CUextMemory_st;

    /// A semaphore another library made: what [`CUexternalSemaphore`] points to.
    #[abi(c = "struct CUextSemaphore_st", opaque)]
    pub struct CUextSemaphore_st;
}

impl Handle for CUdevice {
    /// The device's number, as its 32 bits.
    #[inline(always)]
    fn number(self) -> Option<u64> {
        Some(self.0.cast_unsigned().into())
    }
}

/// A context.
pub type CUcontext = *mut CUctx_st;
/// A stream. Null is the context's default stream.
pub type CUstream = *mut CUstream_st;
/// An event.
pub type CUevent = *mut CUevent_st;
/// A module.
pub type CUmodule = *mut CUmod_st;
/// A kernel of a module, as a launch takes it.
pub type CUfunction = *mut CUfunc_st;
/// A library of kernels.
pub type CUlibrary = *mut CUlib_st;
/// A kernel of a library. A launch takes it cast to a [`CUfunction`].
pub type CUkernel = *mut CUkern_st;
/// A graph.
pub type CUgraph = *mut CUgraph_st;
/// A node of a graph.
pub type CUgraphNode = *mut CUgraphNode_st;
/// An executable graph.
pub type CUgraphExec = *mut CUgraphExec_st;
/// A green context.
pub type CUgreenCtx = *mut CUgreenCtx_st;
/// The description a green context is made from.
pub type CUdevResourceDesc = *mut CUdevResourceDesc_st;
/// Imported memory.
pub type CUexternalMemory = *mut CUextMemory_st;
/// An imported semaphore.
pub type CUexternalSemaphore = *mut CUextSemaphore_st;

/// An address in a device's memory: a number, which the host cannot read through. 0 is none.
pub type CUdeviceptr = c_ulonglong;
/// A piece of device memory not yet mapped anywhere. 0 is none.
pub type CUmemGenericAllocationHandle = c_ulonglong;
