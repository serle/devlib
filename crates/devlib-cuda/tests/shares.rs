//! What a device shares, on the real device: managed memory advised and fetched, what the
//! driver says of a pointer, an allocation exported as a file descriptor and imported again,
//! a range exported as a dma-buf, and a share of the device's processors with a context of
//! its own.
//!
//! No module is loaded and no kernel is launched. Where the library or a device is absent,
//! the test says so and passes.

use core::ffi::{c_int, c_uint, c_void};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use devlib::LoadError;
use devlib::test_util::{Watch, absent};
use devlib_cuda::{abi, cuMemAdvise_v2, cuMemGetHandleForAddressRange};
use worldports::{Call, DmaBuf, LendFd, Os, ShareFds, World};
use worldports_host::observed;

/// The entries the test calls. The floor is the newest of them: green contexts.
#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:shares" = devlib::Version::number(12040)))]
struct Shares {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceCanAccessPeer: _,
    cuCtxCreate_v2: _,
    cuCtxDestroy_v2: _,
    cuCtxSynchronize: _,
    cuMemAlloc_v2: _,
    cuMemAllocManaged: _,
    cuMemFree_v2: _,
    cuMemAdvise_v2: _,
    cuMemPrefetchAsync_v2: _,
    cuPointerGetAttribute: _,
    cuMemGetAllocationGranularity: _,
    cuMemAddressReserve: _,
    cuMemAddressFree: _,
    cuMemCreate: _,
    cuMemRelease: _,
    cuMemMap: _,
    cuMemUnmap: _,
    cuMemExportToShareableHandle: _,
    cuMemImportFromShareableHandle: _,
    cuMemGetHandleForAddressRange: _,
    cuFlushGPUDirectRDMAWrites: _,
    cuDeviceGetDevResource: _,
    cuDevSmResourceSplitByCount: _,
    cuDevResourceGenerateDesc: _,
    cuGreenCtxCreate: _,
    cuGreenCtxDestroy: _,
    cuCtxFromGreenCtx: _,
}

type Bound<W> = devlib_cuda::Bound<W, &'static Shares>;

const OK: abi::CUresult = abi::CUresult::SUCCESS;

/// The kind of memory the driver says `at` is, and whether it says it is managed.
fn kind<W: World>(gpu: &Bound<W>, at: abi::CUdeviceptr) -> (c_uint, bool) {
    let mut kind: c_uint = 77;
    let attribute = abi::CUpointer_attribute::MEMORY_TYPE;
    // SAFETY: the attribute is an `unsigned int`, which `kind` is valid for the write of.
    let asked = unsafe { gpu.cuPointerGetAttribute((&raw mut kind).cast(), attribute, at) };
    assert_eq!(asked, OK);
    // The header does not say how wide this answer is, so there is room for an `int` and the
    // first byte is read.
    let mut managed = [0x77_u8; 4];
    let attribute = abi::CUpointer_attribute::IS_MANAGED;
    // SAFETY: `managed` is valid for a write of up to four bytes.
    let asked = unsafe { gpu.cuPointerGetAttribute(managed.as_mut_ptr().cast(), attribute, at) };
    assert_eq!(asked, OK);
    assert!(managed[0] <= 1, "{managed:?}");
    (kind, managed[0] == 1)
}

/// Managed memory advised and fetched to the device, and what the driver says of it and of
/// device memory.
fn managed_memory<W: World>(gpu: &Bound<W>, device: abi::CUdevice) {
    let (mut managed, mut plain): (abi::CUdeviceptr, abi::CUdeviceptr) = (0, 0);
    let global = abi::CUmemAttach_flags::GLOBAL.bits();
    // SAFETY: each out argument is valid for its write; the memory is freed once, below.
    let answered = unsafe { gpu.cuMemAllocManaged(&raw mut managed, 1 << 16, global) };
    assert_eq!(answered, OK, "cuMemAllocManaged");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuMemAlloc_v2(&raw mut plain, 1 << 16) };
    assert_eq!(answered, OK, "cuMemAlloc_v2");
    let on_device = abi::CUmemLocation {
        r#type: abi::CUmemLocationType::DEVICE,
        id: device.0,
    };
    let advice = abi::CUmem_advise::SET_READ_MOSTLY;
    // SAFETY: the range is the managed memory allocated above; a null stream is the context's
    // own.
    let answered = unsafe { gpu.cuMemAdvise_v2(managed, 1 << 16, advice, on_device) };
    assert_eq!(answered, OK, "cuMemAdvise_v2");
    // SAFETY: as above.
    let answered =
        unsafe { gpu.cuMemPrefetchAsync_v2(managed, 1 << 16, on_device, 0, core::ptr::null_mut()) };
    assert_eq!(answered, OK, "cuMemPrefetchAsync_v2");
    // SAFETY: as above.
    let answered = unsafe { gpu.cuCtxSynchronize() };
    assert_eq!(answered, OK, "cuCtxSynchronize");
    // The header's `CUmemorytype`: 2 is device memory, which managed memory fetched to the
    // device is too.
    assert_eq!(
        [kind(gpu, plain), kind(gpu, managed)],
        [(2, false), (2, true)]
    );
    // Advice on memory that is not managed is the program's mistake.
    // SAFETY: the range is the device memory allocated above.
    let refused = unsafe { gpu.cuMemAdvise_v2(plain, 1 << 16, advice, on_device) };
    assert_eq!(refused, abi::CUresult::INVALID_VALUE);
    // SAFETY: the memory came from the calls above, no work names it, and it is not used
    // again.
    let answered = unsafe { gpu.always().cuMemFree_v2(managed) };
    assert_eq!(answered, OK, "cuMemFree_v2");
    // SAFETY: as above.
    let answered = unsafe { gpu.always().cuMemFree_v2(plain) };
    assert_eq!(answered, OK, "cuMemFree_v2");
}

/// An allocation exported as a file descriptor and imported again, and the range it is mapped
/// at exported as a dma-buf. Each descriptor the driver answers is adopted into the world, and
/// lent back to the call that reads it.
fn exports<W: ShareFds>(gpu: &Bound<W>, device: abi::CUdevice) -> abi::CUresult {
    let by_descriptor = abi::CUmemAllocationHandleType::POSIX_FILE_DESCRIPTOR;
    let prop = abi::CUmemAllocationProp {
        r#type: abi::CUmemAllocationType::PINNED,
        requestedHandleTypes: by_descriptor,
        location: abi::CUmemLocation {
            r#type: abi::CUmemLocationType::DEVICE,
            id: device.0,
        },
        ..Default::default()
    };
    let (mut size, mut range, mut allocation) = (0_usize, 0, 0);
    let minimum = abi::CUmemAllocationGranularity_flags::MINIMUM;
    // SAFETY: each out argument is valid for its write and `prop` for the read; the range and
    // the allocation are given back once, below.
    let sized =
        unsafe { gpu.cuMemGetAllocationGranularity(&raw mut size, &raw const prop, minimum) };
    assert_eq!(sized, OK);
    // SAFETY: as above.
    let reserved = unsafe { gpu.cuMemAddressReserve(&raw mut range, size, 0, 0, 0) };
    // SAFETY: as above.
    let created = unsafe { gpu.cuMemCreate(&raw mut allocation, size, &raw const prop, 0) };
    assert_eq!([reserved, created], [OK; 2]);
    // SAFETY: the range is reserved and unmapped, and the allocation is live and of its size.
    let mapped = unsafe { gpu.cuMemMap(range, size, 0, allocation, 0) };
    assert_eq!(mapped, OK);

    let mut descriptor: c_int = -1;
    // SAFETY: for a file descriptor the handle is an `int`, which `descriptor` is valid for
    // the write of; the allocation is live.
    let exported = unsafe {
        gpu.cuMemExportToShareableHandle((&raw mut descriptor).cast(), allocation, by_descriptor, 0)
    };
    assert_eq!(exported, OK);
    assert!(descriptor > 2, "{descriptor}");
    let os = gpu.world().os();
    // SAFETY: the driver answered a descriptor that is this test's to close, once.
    let descriptor = os
        .adopt_fd(unsafe { OwnedFd::from_raw_fd(descriptor) })
        .expect("the world adopts the exported descriptor");
    let mut imported: abi::CUmemGenericAllocationHandle = 0;
    let lent = descriptor.lend_fd().expect("a world over the kernel lends");
    let as_pointer = core::ptr::without_provenance_mut::<c_void>(
        usize::try_from(lent.as_raw_fd()).expect("not negative"),
    );
    // SAFETY: `imported` is valid for the write, and a file descriptor is passed as the
    // pointer's value; the import is released once, below.
    let import =
        unsafe { gpu.cuMemImportFromShareableHandle(&raw mut imported, as_pointer, by_descriptor) };
    assert_eq!(import, OK);
    assert_ne!(imported, 0);
    drop(descriptor);

    // A dma-buf of the range: this card and driver may not offer one, which is the listed
    // answer.
    let mut dma_buf: c_int = -1;
    let as_dma_buf = abi::CUmemRangeHandleType::DMA_BUF_FD;
    // SAFETY: the handle is an `int`, which `dma_buf` is valid for the write of, and the range
    // is mapped.
    let ranged = unsafe {
        gpu.cuMemGetHandleForAddressRange((&raw mut dma_buf).cast(), range, size, as_dma_buf, 0)
    };
    if ranged == OK {
        // SAFETY: the driver answered a descriptor that is this test's to close, once.
        let adopted = os
            .adopt_fd(unsafe { OwnedFd::from_raw_fd(dma_buf) })
            .expect("the world adopts the dma-buf");
        let dma_buf = DmaBuf::from_exported(adopted, size);
        assert_eq!(dma_buf.size(), size);
        assert!(dma_buf.lend_fd().expect("lent").as_raw_fd() > 2);
    } else {
        assert_eq!(
            (ranged, dma_buf),
            (abi::CUresult::NOT_SUPPORTED, -1),
            "the one listed failure, and nothing stored"
        );
    }
    // SAFETY: a context is current.
    let flushed = unsafe {
        gpu.cuFlushGPUDirectRDMAWrites(
            abi::CUflushGPUDirectRDMAWritesTarget::CURRENT_CTX,
            abi::CUflushGPUDirectRDMAWritesScope::OWNER,
        )
    };
    assert_eq!(flushed, OK);

    // SAFETY: the import and the allocation are live, the range is mapped and then reserved,
    // no work names any of them, and none is used again.
    let answered = unsafe { gpu.always().cuMemRelease(imported) };
    assert_eq!(answered, OK, "cuMemRelease");
    // SAFETY: as above.
    let answered = unsafe { gpu.always().cuMemUnmap(range, size) };
    assert_eq!(answered, OK, "cuMemUnmap");
    // SAFETY: as above.
    let answered = unsafe { gpu.always().cuMemRelease(allocation) };
    assert_eq!(answered, OK, "cuMemRelease");
    // SAFETY: as above.
    let answered = unsafe { gpu.always().cuMemAddressFree(range, size) };
    assert_eq!(answered, OK, "cuMemAddressFree");
    ranged
}

/// A share of the device's processors, and the context that stands for it.
fn a_green_context<W: World>(gpu: &Bound<W>, device: abi::CUdevice) {
    let mut all = abi::CUdevResource::default();
    // SAFETY: `all` is valid for the write.
    let asked =
        unsafe { gpu.cuDeviceGetDevResource(device, &raw mut all, abi::CUdevResourceType::SM) };
    assert_eq!(asked, OK);
    // SAFETY: the driver answered a resource of processors, whose member this is.
    let processors = unsafe { all.sm.sm.smCount };
    assert!(processors >= 2, "{processors}");
    let (mut share, mut rest) = (abi::CUdevResource::default(), abi::CUdevResource::default());
    let mut groups: c_uint = 1;
    // SAFETY: each out argument is valid for its write, `groups` says `share` is one resource,
    // and `all` is valid for the read.
    let split = unsafe {
        gpu.cuDevSmResourceSplitByCount(
            &raw mut share,
            &raw mut groups,
            &raw const all,
            &raw mut rest,
            0,
            2,
        )
    };
    assert_eq!((split, groups), (OK, 1));
    // SAFETY: as above.
    let shared = unsafe { share.sm.sm.smCount };
    // SAFETY: as above.
    let left = unsafe { rest.sm.sm.smCount };
    assert!(
        shared >= 2 && shared + left == processors,
        "{shared} and {left} of {processors}"
    );
    let mut description: abi::CUdevResourceDesc = core::ptr::null_mut();
    // SAFETY: `description` is valid for the write, and `share` is one resource.
    let described =
        unsafe { gpu.cuDevResourceGenerateDesc(&raw mut description, &raw mut share, 1) };
    assert_eq!(described, OK);
    let mut green: abi::CUgreenCtx = core::ptr::null_mut();
    // The header's `CU_GREEN_CTX_DEFAULT_STREAM`, which the call requires.
    let default_stream: c_uint = 1;
    // SAFETY: `green` is valid for the write, and the description came from the call above;
    // the green context is destroyed once, below.
    let created =
        unsafe { gpu.cuGreenCtxCreate(&raw mut green, description, device, default_stream) };
    assert_eq!(created, OK);
    let mut context: abi::CUcontext = core::ptr::null_mut();
    // SAFETY: `context` is valid for the write, and the green context is live.
    let converted = unsafe { gpu.cuCtxFromGreenCtx(&raw mut context, green) };
    assert_eq!(converted, OK);
    assert!(!context.is_null());
    // SAFETY: the green context is live, nothing was made in it, and neither it nor the
    // context that stands for it is used again.
    let destroyed = unsafe { gpu.always().cuGreenCtxDestroy(green) };
    assert_eq!(destroyed, OK);
}

#[test]
fn memory_is_advised_exported_and_imported_and_a_share_of_the_device_has_a_context() {
    let watch = Watch::family("cuda");
    let w = observed! { observer: watch.clone() };
    let gpu = match Shares::resolve(&w) {
        Ok(gpu) => gpu,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libcuda.so.1 is not installed");
        }
        Err(LoadError::NotOffered { .. } | LoadError::Mismatch { .. }) => {
            return absent("the driver is older than 12.4, which has no green contexts");
        }
        Err(other) => panic!("libcuda is installed and did not resolve: {other}"),
    };
    // SAFETY: `cuInit` takes 0.
    let started = unsafe { gpu.cuInit(0) };
    assert_eq!(started, OK);
    let mut device = abi::CUdevice::INVALID;
    // SAFETY: `device` is valid for the write.
    let got = unsafe { gpu.cuDeviceGet(&raw mut device, 0) };
    if got != OK {
        return absent("the driver lists no device");
    }
    let mut reads: c_int = 77;
    // SAFETY: `reads` is valid for the write.
    let asked = unsafe { gpu.cuDeviceCanAccessPeer(&raw mut reads, device, device) };
    assert_eq!((asked, reads), (OK, 0), "a device is no peer of itself");
    let mut context: abi::CUcontext = core::ptr::null_mut();
    // SAFETY: `context` is valid for the write; the context is destroyed once, below.
    let created = unsafe { gpu.cuCtxCreate_v2(&raw mut context, 0, device) };
    assert_eq!(created, OK);
    managed_memory(&gpu, device);
    let dma_buf = exports(&gpu, device);
    a_green_context(&gpu, device);
    // SAFETY: the context came from the call above, everything made in it is gone, and it is
    // not used again.
    let destroyed = unsafe { gpu.always().cuCtxDestroy_v2(context) };
    assert_eq!(destroyed, OK);

    assert_eq!(
        watch.all().len(),
        29 + 2,
        "every entry of the table, and the two calls of binding: {:?}",
        watch.all()
    );
    assert!(watch.all().values().all(|seen| seen.refused == 0));
    // One call failed for certain, the advice on memory that is not managed; and the dma-buf,
    // where the card offers none.
    let failed = |entry: &str| watch.of(entry).failed;
    assert_eq!(
        failed(cuMemGetHandleForAddressRange::ENTRY),
        u32::from(dma_buf != OK),
        "an answer that is no success is told as a failure"
    );
    assert_eq!(failed(cuMemAdvise_v2::ENTRY), 1);
    let failures: u32 = watch.all().values().map(|seen| seen.failed).sum();
    assert_eq!(
        failures,
        1 + failed(cuMemGetHandleForAddressRange::ENTRY),
        "{:?}",
        watch.all()
    );
}
