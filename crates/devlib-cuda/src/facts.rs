//! What a device can do, read once with `cuDeviceGetAttribute`: [`Facts`].

use core::ffi::c_int;

use devlib::Binds;
use worldports::Call;
use worldports::World;

use crate::abi::CUdevice_attribute as A;
use crate::catalogue::{Bound, cuDeviceGetAttribute};
use crate::context::{Context, Uuid};
use crate::error::{CallError, check};

/// How far a network card's writes to the device's memory are ordered without a flush
/// (`CUGPUDirectRDMAWritesOrdering`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WritesOrdering {
    /// No ordering: the device's own work may see a later write before an earlier one; a
    /// flush ([`Context::flush_rdma_writes`]) orders them.
    None,
    /// Ordered as seen by the device that owns the memory.
    Owner,
    /// Ordered as seen by every device.
    AllDevices,
    /// A value this crate does not know.
    Other(c_int),
}

/// What a device can do, as the driver answers it: the facts the sharing design reads to
/// choose how memory moves between this GPU and a network card, a peer or the host.
///
/// How much of BAR1 there is and is free is no attribute of this driver: `devlib-nvml`'s
/// `Device::bar1` reads it, for the device of the same [`uuid`](Self::uuid).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    /// The device's UUID.
    pub uuid: Uuid,
    /// A network card can read and write the device's memory (`GPUDirect` RDMA).
    pub gpu_direct_rdma: bool,
    /// ... and memory mapped through the virtual memory management calls.
    pub gpu_direct_rdma_vmm: bool,
    /// How far a card's writes are ordered without a flush.
    pub writes_ordering: WritesOrdering,
    /// The ways a card's writes can be flushed, one bit each
    /// (`CU_FLUSH_GPU_DIRECT_RDMA_WRITES_OPTION_*`: 1 the host call, 2 a stream operation).
    pub flush_writes_options: u32,
    /// A stream can make another device's writes visible in order.
    pub can_flush_remote_writes: bool,
    /// The link to the host carries atomic operations.
    pub host_native_atomics: bool,
    /// Address ranges and allocations can be made apart and mapped (`VmmAllocation`).
    pub vmm: bool,
    /// Device memory can be exported as a dma-buf.
    pub dma_buf: bool,
    /// The host and the device can use managed memory at the same time.
    pub concurrent_managed_access: bool,
}

impl Facts {
    /// Reads the facts of `context`'s device.
    ///
    /// # Errors
    ///
    /// The first refusal of `cuDeviceGetAttribute` (`INVALID_VALUE` for an attribute the
    /// driver does not know).
    pub fn of<W: World, T>(lib: &Bound<W, T>, context: &Context<W>) -> Result<Self, CallError>
    where
        T: Binds<cuDeviceGetAttribute>,
    {
        let device = context.device();
        let read = |attribute: A| -> Result<c_int, CallError> {
            let mut value: c_int = 0;
            // SAFETY: `value` is valid for the write, and the device is the driver's: the
            // context holds its primary retain.
            let code = unsafe { lib.cuDeviceGetAttribute(&raw mut value, attribute, device) };
            check(cuDeviceGetAttribute::ENTRY, code)?;
            Ok(value)
        };
        let ordering = match read(A::GPU_DIRECT_RDMA_WRITES_ORDERING)? {
            0 => WritesOrdering::None,
            100 => WritesOrdering::Owner,
            200 => WritesOrdering::AllDevices,
            other => WritesOrdering::Other(other),
        };
        Ok(Self {
            uuid: context.uuid(),
            gpu_direct_rdma: read(A::GPU_DIRECT_RDMA_SUPPORTED)? != 0,
            gpu_direct_rdma_vmm: read(A::GPU_DIRECT_RDMA_WITH_CUDA_VMM_SUPPORTED)? != 0,
            writes_ordering: ordering,
            flush_writes_options: u32::try_from(read(A::GPU_DIRECT_RDMA_FLUSH_WRITES_OPTIONS)?)
                .unwrap_or(0),
            can_flush_remote_writes: read(A::CAN_FLUSH_REMOTE_WRITES)? != 0,
            host_native_atomics: read(A::HOST_NATIVE_ATOMIC_SUPPORTED)? != 0,
            vmm: read(A::VIRTUAL_MEMORY_MANAGEMENT_SUPPORTED)? != 0,
            dma_buf: read(A::DMA_BUF_SUPPORTED)? != 0,
            concurrent_managed_access: read(A::CONCURRENT_MANAGED_ACCESS)? != 0,
        })
    }
}
