//! Memory imported: an opaque descriptor, a dma-buf, or host pages.

use core::ptr::NonNull;
use std::io::ErrorKind;
use std::os::fd::AsRawFd;

use devlib::{Counted, Creator};
use worldports::{Call, DescriptorKind, DmaBuf, FdOf, LendFd, OpaqueFd, Os, ShareFds, World};

use super::{Allocated, Exports, Memory, allocate, refused};
use crate::abi;
use crate::catalogue::{
    vkAllocateMemory, vkGetMemoryFdPropertiesKHR, vkGetMemoryHostPointerPropertiesEXT,
};
use crate::device::{DMA_BUF, Device, HOST_POINTER, MEMORY_FD};
use crate::error::{CreateError, Refusal, check};
use crate::handover::{GivenUp, give_up};
use crate::physical::Properties;

/// An opaque descriptor to import as memory.
#[derive(Debug)]
pub struct OpaqueImport<F> {
    /// The descriptor, an opaque memory export of a device with this device's UUIDs.
    pub fd: OpaqueFd<F>,
    /// The bytes to import, no more than the export's allocation.
    pub size: u64,
    /// A memory type the export is compatible with.
    pub memory_type: u32,
}

/// A dma-buf to import as memory, as the lowest type with `wanted` among those the driver
/// offers it.
#[derive(Debug)]
pub struct DmaBufImport<F> {
    /// The dma-buf; its size is the import's.
    pub buf: DmaBuf<F>,
    /// The properties the type must have.
    pub wanted: Properties,
}

/// Host pages to import as memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostImport {
    /// Their first byte, aligned to the device's `min_imported_host_pointer_alignment`.
    pub address: NonNull<u8>,
    /// Their length, a multiple of that alignment.
    pub len: u64,
}

impl<W: World> Memory<W> {
    /// Imports an opaque descriptor as memory (`vkAllocateMemory` with
    /// `VkImportMemoryFdInfoKHR`). The driver takes the descriptor on success; on a failure it
    /// comes back open, whatever the driver did with the number it was given.
    ///
    /// # Errors
    ///
    /// The spec back, with: `NotEnabled` for a device made without
    /// `VK_KHR_external_memory_fd`; `NoMemoryType`; `Forked`; the world's refusal to duplicate
    /// or give up the descriptor (`Unadopted`); the library's refusal.
    ///
    /// After the library refused one, do not count on allocating again in this process. NVIDIA's
    /// driver (580) refuses a size past the export's and a descriptor that is no export, but
    /// later allocations of device memory may then fail with `VK_ERROR_OUT_OF_DEVICE_MEMORY` in
    /// the whole process, a new instance's too, until some device memory is freed or a device is
    /// destroyed. The process that exported the memory is not touched.
    ///
    /// # Safety
    ///
    /// An opaque descriptor names nothing the process can read: `spec.fd` is an opaque memory
    /// export (Vulkan's, or another API's that names Vulkan's opaque type as compatible) of a
    /// device whose device and driver UUIDs are this device's; `spec.size` and
    /// `spec.memory_type` are the exported allocation's own size and type index, which Vulkan's
    /// valid usage asks for and a descriptor does not tell; and the export is not of a
    /// dedicated allocation, which this crate never imports as one.
    ///
    /// No other thread places a descriptor at the top of the table (`dup2`, `dup3` or
    /// `F_DUPFD` aimed within [`RESERVE`](devlib::handover::RESERVE) of the soft
    /// `RLIMIT_NOFILE`) during the call, and fewer than the soft limit less `RESERVE`
    /// descriptors are open (else an ordinary `dup` lands there too): the number the import is
    /// given is placed there, and is closed after a failure only while it is still the same
    /// file. devlib's own imports hold one lock for this, so they never race each other.
    pub unsafe fn import_opaque_fd(
        device: &Device<W>,
        spec: OpaqueImport<FdOf<W>>,
    ) -> Result<Self, CreateError<OpaqueImport<FdOf<W>>>>
    where
        W: ShareFds,
    {
        let entry = vkAllocateMemory::ENTRY;
        let Some(creator) = Creator::over(device.world(), [device.creator()]) else {
            return refused(entry, spec, Refusal::Forked);
        };
        if !device.extensions().memory_fd {
            return refused(entry, spec, Refusal::NotEnabled(MEMORY_FD));
        }
        let Some(kind) = device
            .physical()
            .facts()
            .memory_types
            .get(spec.memory_type)
            .copied()
        else {
            return refused(entry, spec, Refusal::NoMemoryType);
        };
        let OpaqueImport {
            fd,
            size,
            memory_type,
        } = spec;
        let back = |fd, why| {
            refused(
                entry,
                OpaqueImport {
                    fd,
                    size,
                    memory_type,
                },
                why,
            )
        };
        let given = match give_up(device.world(), fd) {
            Ok(given) => given,
            Err((fd, why)) => return back(fd, why),
        };
        let import = abi::VkImportMemoryFdInfoKHR {
            handleType: abi::VkExternalMemoryHandleTypeFlags::OPAQUE_FD_BIT,
            fd: given.number(),
            ..abi::VkImportMemoryFdInfoKHR::new()
        };
        let info = abi::VkMemoryAllocateInfo {
            pNext: (&raw const import).cast(),
            allocationSize: size,
            memoryTypeIndex: memory_type,
            ..abi::VkMemoryAllocateInfo::new()
        };
        // SAFETY: the caller's contract for the descriptor; the structures are live for the
        // call; the number is the program's to give.
        match unsafe { imported(device, &info, given) } {
            Ok(raw) => Ok(Self::adopted(
                device,
                creator,
                raw,
                size,
                memory_type,
                kind.properties,
            )),
            Err((why, keep)) => back(OpaqueFd::new(keep), why),
        }
    }

    /// Imports a dma-buf as memory, whole, as the lowest type with `spec.wanted` among those
    /// the driver offers it (`vkGetMemoryFdPropertiesKHR`, then `vkAllocateMemory` with
    /// `VkImportMemoryFdInfoKHR`). On a failure the dma-buf comes back open.
    ///
    /// # Errors
    ///
    /// The spec back, with: `NotEnabled` for a device made without
    /// `VK_EXT_external_memory_dma_buf`; `WrongKind` where the descriptor is not a dma-buf
    /// (`DmaBuf::from_exported` takes any descriptor), `WrongSize` where its `size()` is not
    /// the buffer's own, both read through the world before any call, and `Unadopted` where
    /// the world cannot read them; `NoMemoryType` where no offered type has `wanted`;
    /// `Forked`; the library's refusal. The kind and size checks are the world's word, as the
    /// family standard's premise has it (a world reads what a descriptor is): a world that
    /// misreads them is the world's fault, not this call's.
    ///
    /// # Safety
    ///
    /// What the device reads and writes through the import is promised
    /// here: the dma-buf's memory is not freed or reused by its exporter while this memory
    /// lives, and every access to it is ordered by the caller against the device's. On
    /// llvmpipe a successful import keeps a descriptor of the driver's own per import.
    ///
    /// No other thread places a descriptor at the top of the table (`dup2`, `dup3` or
    /// `F_DUPFD` aimed within [`RESERVE`](devlib::handover::RESERVE) of the soft
    /// `RLIMIT_NOFILE`) during the call, and fewer than the soft limit less `RESERVE`
    /// descriptors are open (else an ordinary `dup` lands there too): the number the import is
    /// given is placed there, and is closed after a failure only while it is still the same
    /// file. devlib's own imports hold one lock for this, so they never race each other.
    pub unsafe fn import_dma_buf(
        device: &Device<W>,
        spec: DmaBufImport<FdOf<W>>,
    ) -> Result<Self, CreateError<DmaBufImport<FdOf<W>>>>
    where
        W: ShareFds,
    {
        let entry = vkAllocateMemory::ENTRY;
        let Some(creator) = Creator::over(device.world(), [device.creator()]) else {
            return refused(entry, spec, Refusal::Forked);
        };
        let ext = device.extensions();
        if !(ext.memory_fd && ext.dma_buf) {
            return refused(entry, spec, Refusal::NotEnabled(DMA_BUF));
        }
        let Some(props) = device.rows().offered::<vkGetMemoryFdPropertiesKHR>() else {
            return refused(entry, spec, Refusal::NotEnabled(MEMORY_FD));
        };
        let os = device.world().os();
        match os.descriptor_kind(&spec.buf) {
            Ok(DescriptorKind::DmaBuf) => {}
            Ok(kind) => return refused(entry, spec, Refusal::WrongKind(kind)),
            Err(e) => return refused(entry, spec, Refusal::Unadopted(e.kind())),
        }
        match os.dma_buf_info(&spec.buf) {
            Ok(info) if info.size == spec.buf.size() as u64 => {}
            Ok(info) => return refused(entry, spec, Refusal::WrongSize { actual: info.size }),
            Err(e) => return refused(entry, spec, Refusal::Unadopted(e.kind())),
        }
        let handle = abi::VkExternalMemoryHandleTypeFlags::DMA_BUF_BIT_EXT;
        let Ok(lent) = spec.buf.lend_fd() else {
            return refused(entry, spec, Refusal::Unadopted(ErrorKind::Unsupported));
        };
        let mut answer = abi::VkMemoryFdPropertiesKHR::new();
        // SAFETY: the device is live; the number is lent for the call and only read; `answer`
        // is valid for the write.
        let code = unsafe {
            props.vkGetMemoryFdPropertiesKHR(
                device.as_ptr(),
                handle,
                lent.as_raw_fd(),
                &raw mut answer,
            )
        };
        if let Err(e) = check(vkGetMemoryFdPropertiesKHR::ENTRY, code) {
            return refused(vkGetMemoryFdPropertiesKHR::ENTRY, spec, e.error().clone());
        }
        let facts = device.physical().facts();
        let Some(memory_type) = facts.memory_types.first(answer.memoryTypeBits, spec.wanted) else {
            return refused(entry, spec, Refusal::NoMemoryType);
        };
        let properties = facts.memory_types.0[memory_type as usize].properties;
        let DmaBufImport { buf, wanted } = spec;
        let size = buf.size();
        let back = |buf, why| refused(entry, DmaBufImport { buf, wanted }, why);
        let given = match give_up(device.world(), buf) {
            Ok(given) => given,
            Err((buf, why)) => return back(buf, why),
        };
        let import = abi::VkImportMemoryFdInfoKHR {
            handleType: handle,
            fd: given.number(),
            ..abi::VkImportMemoryFdInfoKHR::new()
        };
        let info = abi::VkMemoryAllocateInfo {
            pNext: (&raw const import).cast(),
            allocationSize: size as u64,
            memoryTypeIndex: memory_type,
            ..abi::VkMemoryAllocateInfo::new()
        };
        // SAFETY: the caller's contract; the size is the dma-buf's and the type one the driver
        // offered for it; the number is the program's to give.
        match unsafe { imported(device, &info, given) } {
            Ok(raw) => Ok(Self::adopted(
                device,
                creator,
                raw,
                size as u64,
                memory_type,
                properties,
            )),
            Err((why, keep)) => back(DmaBuf::from_exported(keep, size), why),
        }
    }

    /// Imports host pages as memory, as the lowest type the driver offers the pointer that is
    /// host-visible, host-coherent and host-cached: ordinary pages are cached by the CPU, and a
    /// device writing them through an uncached type could leave lines the CPU reads stale.
    ///
    /// # Errors
    ///
    /// The spec back, with, before any call: `NotEnabled` for a device made without
    /// `VK_EXT_external_memory_host`; `Misaligned` for an address or length not a multiple of
    /// `min_imported_host_pointer_alignment` (the driver does not check); `Forked`. Then
    /// `NoMemoryType` where no offered type is cached; the library's refusal.
    ///
    /// # Safety
    ///
    /// The `len` bytes at `address` are ordinary cached pages of an anonymous, memfd or shmem
    /// mapping, stay mapped at that address until the memory's last count is dropped, and are
    /// not a shared mapping of a file on a block device. The import pins them until then.
    pub unsafe fn import_host(
        device: &Device<W>,
        spec: HostImport,
    ) -> Result<Self, CreateError<HostImport>> {
        let entry = vkAllocateMemory::ENTRY;
        let Some(creator) = Creator::over(device.world(), [device.creator()]) else {
            return refused(entry, spec, Refusal::Forked);
        };
        let facts = device.physical().facts();
        let alignment = facts.min_imported_host_pointer_alignment;
        let Some(props) = device
            .rows()
            .offered::<vkGetMemoryHostPointerPropertiesEXT>()
        else {
            return refused(entry, spec, Refusal::NotEnabled(HOST_POINTER));
        };
        if !device.extensions().host_pointer || alignment == 0 {
            return refused(entry, spec, Refusal::NotEnabled(HOST_POINTER));
        }
        let address = spec.address.as_ptr() as usize as u64;
        if !address.is_multiple_of(alignment)
            || !spec.len.is_multiple_of(alignment)
            || spec.len == 0
        {
            return refused(entry, spec, Refusal::Misaligned { alignment });
        }
        let handle = abi::VkExternalMemoryHandleTypeFlags::HOST_ALLOCATION_BIT_EXT;
        let mut answer = abi::VkMemoryHostPointerPropertiesEXT::new();
        // SAFETY: the device is live; the pointer is only looked up; `answer` is valid for the
        // write.
        let code = unsafe {
            props.vkGetMemoryHostPointerPropertiesEXT(
                device.as_ptr(),
                handle,
                spec.address.as_ptr().cast_const().cast(),
                &raw mut answer,
            )
        };
        if let Err(e) = check(vkGetMemoryHostPointerPropertiesEXT::ENTRY, code) {
            return refused(
                vkGetMemoryHostPointerPropertiesEXT::ENTRY,
                spec,
                e.error().clone(),
            );
        }
        let cached = Properties::HOST_VISIBLE | Properties::HOST_COHERENT | Properties::HOST_CACHED;
        let Some(memory_type) = facts.memory_types.first(answer.memoryTypeBits, cached) else {
            return refused(entry, spec, Refusal::NoMemoryType);
        };
        let import = abi::VkImportMemoryHostPointerInfoEXT {
            handleType: handle,
            pHostPointer: spec.address.as_ptr().cast(),
            ..abi::VkImportMemoryHostPointerInfoEXT::new()
        };
        let info = abi::VkMemoryAllocateInfo {
            pNext: (&raw const import).cast(),
            allocationSize: spec.len,
            memoryTypeIndex: memory_type,
            ..abi::VkMemoryAllocateInfo::new()
        };
        // SAFETY: the caller's contract for the pages; alignment and length were checked; the
        // type is one the driver offered the pointer.
        match unsafe { allocate(device, &info) } {
            Ok(raw) => Ok(Self::adopted(
                device,
                creator,
                raw,
                spec.len,
                memory_type,
                facts.memory_types.0[memory_type as usize].properties,
            )),
            Err(why) => refused(entry, spec, why),
        }
    }

    fn adopted(
        device: &Device<W>,
        creator: Creator,
        raw: NonNull<abi::VkDeviceMemory_T>,
        size: u64,
        memory_type: u32,
        properties: Properties,
    ) -> Self {
        Self {
            counted: Counted::with_creator(
                Allocated {
                    raw,
                    device: device.clone(),
                    size,
                    memory_type,
                    properties,
                    exports: Exports::empty(),
                    mapped: None,
                },
                creator,
            ),
        }
    }
}

/// Allocates an import of the number `given` holds: on success the duplicate is closed; on a
/// failure the number is settled and the duplicate comes back, the caller's.
///
/// # Safety
///
/// As [`allocate`], and `info` imports `given.number()`, in this one call.
unsafe fn imported<W: ShareFds>(
    device: &Device<W>,
    info: &abi::VkMemoryAllocateInfo,
    given: GivenUp<FdOf<W>>,
) -> Result<NonNull<abi::VkDeviceMemory_T>, (Refusal, FdOf<W>)> {
    // SAFETY: the caller's contract.
    match unsafe { allocate(device, info) } {
        Ok(raw) => {
            given.succeeded(device.world());
            Ok(raw)
        }
        // SAFETY: the number was handed to this one allocation, which failed.
        Err(why) => Err((why, unsafe { given.settle_failed(device.world()) })),
    }
}
