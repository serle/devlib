//! More of the library on the real device, where no call can be refused but several answer a
//! failure of their own: the names of codes, the device by its PCI address, the primary
//! context held and given back, the stack of contexts, memory made by pieces and mapped, and
//! what the driver answers a registration made twice and two events never recorded. The
//! observer is told each failure as a failure, with its code.
//!
//! No module is loaded and no kernel is launched. Where the library or a device is absent,
//! the test says so and passes.

use core::ffi::{CStr, c_char, c_int, c_uint, c_void};

use devlib::LoadError;
use devlib::test_util::{Seen, Watch, absent};
use devlib_cuda::{
    abi, cuEventElapsedTime, cuMemAddressFree, cuMemAddressReserve, cuMemCreate, cuMemFree_v2,
    cuMemHostRegister_v2, cuMemHostUnregister, cuMemMap, cuMemRelease, cuMemUnmap,
};
use worldports::{Call, World};
use worldports_host::observed;

/// The entries the test calls. The floor is the newest of them: retaining an allocation.
#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:context" = devlib::Version::number(11000)))]
struct Contexts {
    cuInit: _,
    cuGetErrorName: _,
    cuGetErrorString: _,
    cuDeviceGetCount: _,
    cuDeviceGet: _,
    cuDeviceGetPCIBusId: _,
    cuDeviceGetByPCIBusId: _,
    cuDevicePrimaryCtxGetState: _,
    cuDevicePrimaryCtxRetain: _,
    cuDevicePrimaryCtxRelease_v2: _,
    cuCtxPushCurrent_v2: _,
    cuCtxPopCurrent_v2: _,
    cuCtxGetCurrent: _,
    cuCtxGetStreamPriorityRange: _,
    cuStreamCreateWithPriority: _,
    cuStreamDestroy_v2: _,
    cuEventCreate: _,
    cuEventElapsedTime: _,
    cuEventDestroy_v2: _,
    cuMemHostRegister_v2: _,
    cuMemHostUnregister: _,
    cuMemAlloc_v2: _,
    cuMemAllocManaged: _,
    cuMemHostAlloc: _,
    cuMemFree_v2: _,
    cuMemGetAllocationGranularity: _,
    cuMemAddressReserve: _,
    cuMemAddressFree: _,
    cuMemCreate: _,
    cuMemRelease: _,
    cuMemMap: _,
    cuMemUnmap: _,
    cuMemSetAccess: _,
    cuMemRetainAllocationHandle: _,
    cuMemGetAllocationPropertiesFromHandle: _,
}

type Bound<W> = devlib_cuda::Bound<W, &'static Contexts>;

const OK: abi::CUresult = abi::CUresult::SUCCESS;

/// One page of the program's own memory, for the driver to pin.
#[repr(C, align(4096))]
struct Page([u8; 4096]);

/// The names and the sentence the library has for a code, and the device by its PCI address.
fn names_and_addresses<W: World>(gpu: &Bound<W>) -> Option<abi::CUdevice> {
    let mut text: *const c_char = core::ptr::null();
    // SAFETY: `text` is valid for the write.
    let named = unsafe { gpu.cuGetErrorName(abi::CUresult::OUT_OF_MEMORY, &raw mut text) };
    assert_eq!(named, OK);
    // SAFETY: the library answered a C string it owns for ever.
    let name = unsafe { CStr::from_ptr(text) };
    assert_eq!(
        name.to_str().ok(),
        Some("CUDA_ERROR_OUT_OF_MEMORY"),
        "the library's name for a code is the one `CUresult` prints"
    );
    assert_eq!(
        abi::CUresult::OUT_OF_MEMORY.to_string(),
        "CUDA_ERROR_OUT_OF_MEMORY"
    );
    text = core::ptr::null();
    // SAFETY: `text` is valid for the write.
    let described = unsafe { gpu.cuGetErrorString(abi::CUresult::NOT_READY, &raw mut text) };
    assert_eq!(described, OK);
    assert!(!text.is_null(), "the sentence was stored");
    // SAFETY: as above.
    let sentence = unsafe { CStr::from_ptr(text) };
    assert!(
        !sentence.is_empty() && sentence != name,
        "a sentence, and not the code's name: {sentence:?}"
    );
    // A code the library does not know is a wrong call: told as a failure, with its code.
    // SAFETY: `text` is valid for the write.
    let unknown = unsafe { gpu.cuGetErrorName(abi::CUresult(31_337), &raw mut text) };
    assert_eq!(unknown, abi::CUresult::INVALID_VALUE);

    let mut devices: c_int = 0;
    // SAFETY: `devices` is valid for the write.
    let counted = unsafe { gpu.cuDeviceGetCount(&raw mut devices) };
    assert_eq!(counted, OK);
    if devices == 0 {
        return None;
    }
    let (mut device, mut again) = (abi::CUdevice::INVALID, abi::CUdevice::INVALID);
    // SAFETY: `device` is valid for the write.
    let got = unsafe { gpu.cuDeviceGet(&raw mut device, 0) };
    assert_eq!(got, OK);
    let mut address: [c_char; 32] = [0; 32];
    // SAFETY: `address` is valid for a write of the 32 bytes the call is told it has.
    let written = unsafe { gpu.cuDeviceGetPCIBusId(address.as_mut_ptr(), 32, device) };
    assert_eq!(written, OK);
    // SAFETY: `again` is valid for the write, and the driver wrote a C string above.
    let found = unsafe { gpu.cuDeviceGetByPCIBusId(&raw mut again, address.as_ptr()) };
    assert_eq!(found, OK);
    assert_eq!(
        again, device,
        "the device is found again by its PCI address"
    );
    Some(device)
}

/// A stream of the greatest priority, and what two events never recorded are answered.
fn streams_and_events<W: World>(gpu: &Bound<W>) {
    // Set the wrong way round, so that a range the driver did not store fails below.
    let (mut least, mut greatest): (c_int, c_int) = (c_int::MIN, c_int::MAX);
    // SAFETY: both out arguments are valid for their writes, and a context is current.
    let ranged = unsafe { gpu.cuCtxGetStreamPriorityRange(&raw mut least, &raw mut greatest) };
    assert_eq!(ranged, OK);
    assert!(greatest <= least, "a lower number is a higher priority");
    let mut stream: abi::CUstream = core::ptr::null_mut();
    // SAFETY: `stream` is valid for the write; the stream is destroyed once, below.
    let created = unsafe {
        gpu.cuStreamCreateWithPriority(
            &raw mut stream,
            abi::CUstream_flags::NON_BLOCKING.bits(),
            greatest,
        )
    };
    assert_eq!(created, OK);
    // SAFETY: the stream is live, nothing is queued on it, and it is not used again.
    let destroyed = unsafe { gpu.always().cuStreamDestroy_v2(stream) };
    assert_eq!(destroyed, OK);

    let mut events: [abi::CUevent; 2] = [core::ptr::null_mut(); 2];
    for event in &mut events {
        // SAFETY: `event` is valid for the write; the event is destroyed once, below.
        let created = unsafe { gpu.cuEventCreate(&raw mut *event, 0) };
        assert_eq!(created, OK);
    }
    let mut milliseconds: f32 = -1.0;
    // SAFETY: `milliseconds` is valid for the write, and both events are live.
    let elapsed = unsafe { gpu.cuEventElapsedTime(&raw mut milliseconds, events[0], events[1]) };
    assert_eq!(
        elapsed,
        abi::CUresult::INVALID_HANDLE,
        "two events never recorded have no time between them"
    );
    for event in events {
        // SAFETY: the event is live, and it is not used again.
        let destroyed = unsafe { gpu.always().cuEventDestroy_v2(event) };
        assert_eq!(destroyed, OK);
    }
}

/// A page registered twice and unregistered twice: the second of each is the program's
/// mistake, and has a code of its own.
fn a_registration_twice<W: World>(gpu: &Bound<W>) {
    let mut page = Box::new(Page([0; 4096]));
    let at = (&raw mut *page).cast::<c_void>();
    // SAFETY: the page is the program's own and outlives the registration, undone below.
    let first = unsafe { gpu.cuMemHostRegister_v2(at, 4096, 0) };
    assert_eq!(first, OK);
    // SAFETY: as above; the driver refuses a second registration of the same pages.
    let second = unsafe { gpu.cuMemHostRegister_v2(at, 4096, 0) };
    assert_eq!(second, abi::CUresult::HOST_MEMORY_ALREADY_REGISTERED);
    // SAFETY: the page is registered, and no work names it.
    let undone = unsafe { gpu.always().cuMemHostUnregister(at) };
    assert_eq!(undone, OK);
    // SAFETY: the page is the program's own; the driver finds no registration of it.
    let again = unsafe { gpu.always().cuMemHostUnregister(at) };
    assert_eq!(again, abi::CUresult::HOST_MEMORY_NOT_REGISTERED);
    drop(page);
}

/// What the driver itself leaves in the out argument of an allocation it refuses: the three
/// rows that say `refused_writes: { .. : zero }` say what was seen here, on a request for no
/// bytes, which the driver answers `INVALID_VALUE`.
fn what_a_refused_allocation_stores<W: World>(gpu: &Bound<W>) {
    let mut dptr: abi::CUdeviceptr = 0xdead;
    // SAFETY: `dptr` is valid for the write; nothing is allocated.
    let device = unsafe { gpu.cuMemAlloc_v2(&raw mut dptr, 0) };
    assert_eq!((device, dptr), (abi::CUresult::INVALID_VALUE, 0));
    let mut dptr: abi::CUdeviceptr = 0xdead;
    let global = abi::CUmemAttach_flags::GLOBAL.bits();
    // SAFETY: as above.
    let managed = unsafe { gpu.cuMemAllocManaged(&raw mut dptr, 0, global) };
    assert_eq!((managed, dptr), (abi::CUresult::INVALID_VALUE, 0));
    let mut page: *mut c_void = core::ptr::dangling_mut();
    // No bytes of host memory is no failure to this driver (it answers success and null), so
    // the request refused is one with a flag the library does not have.
    // SAFETY: `page` is valid for the write; nothing is allocated.
    let host = unsafe { gpu.cuMemHostAlloc(&raw mut page, 4096, 1 << 31) };
    assert_eq!((host, page.is_null()), (abi::CUresult::INVALID_VALUE, true));
}

/// Managed memory, and memory made by pieces: an address range, an allocation, the two
/// mapped together, and all of it undone in the order that keeps each piece valid.
fn memory_by_pieces<W: World>(gpu: &Bound<W>, device: abi::CUdevice) {
    let mut managed: abi::CUdeviceptr = 0;
    let global = abi::CUmemAttach_flags::GLOBAL.bits();
    // SAFETY: `managed` is valid for the write; the memory is freed once, below.
    let allocated = unsafe { gpu.cuMemAllocManaged(&raw mut managed, 4096, global) };
    assert_eq!(allocated, OK);
    // SAFETY: the memory came from the call above, no work names it, and it is not used again.
    let freed = unsafe { gpu.always().cuMemFree_v2(managed) };
    assert_eq!(freed, OK);

    let location = abi::CUmemLocation {
        r#type: abi::CUmemLocationType::DEVICE,
        id: device.0,
    };
    let prop = abi::CUmemAllocationProp {
        r#type: abi::CUmemAllocationType::PINNED,
        location,
        ..Default::default()
    };
    let mut size: usize = 0;
    let minimum = abi::CUmemAllocationGranularity_flags::MINIMUM;
    // SAFETY: `size` is valid for the write and `prop` for the read.
    let sized =
        unsafe { gpu.cuMemGetAllocationGranularity(&raw mut size, &raw const prop, minimum) };
    assert_eq!(sized, OK);
    assert!(size.is_power_of_two() && size >= 4096, "{size}");

    let mut range: abi::CUdeviceptr = 0;
    // SAFETY: `range` is valid for the write; the range is given back once, below.
    let reserved = unsafe { gpu.cuMemAddressReserve(&raw mut range, size, 0, 0, 0) };
    assert_eq!(reserved, OK);
    let mut allocation: abi::CUmemGenericAllocationHandle = 0;
    // SAFETY: `allocation` is valid for the write and `prop` for the read; the allocation is
    // released once, below.
    let made = unsafe { gpu.cuMemCreate(&raw mut allocation, size, &raw const prop, 0) };
    assert_eq!(made, OK);
    // SAFETY: the range is reserved and unmapped, and the allocation is live and of its size.
    let mapped = unsafe { gpu.cuMemMap(range, size, 0, allocation, 0) };
    assert_eq!(mapped, OK);
    let access = abi::CUmemAccessDesc {
        location,
        flags: abi::CUmemAccess_flags::READWRITE,
    };
    // SAFETY: the range is mapped, and `access` is one description, valid for the read.
    let allowed = unsafe { gpu.cuMemSetAccess(range, size, &raw const access, 1) };
    assert_eq!(allowed, OK);

    let mut read_back = abi::CUmemAllocationProp::default();
    // Preset to what the assertion below refuses: the first device's number is zero.
    read_back.location.id = -1;
    // SAFETY: `read_back` is valid for the write, and the allocation is live.
    let asked =
        unsafe { gpu.cuMemGetAllocationPropertiesFromHandle(&raw mut read_back, allocation) };
    assert_eq!(asked, OK);
    assert_eq!(read_back.r#type, abi::CUmemAllocationType::PINNED);
    assert_eq!(read_back.location.id, device.0);
    let mut held: abi::CUmemGenericAllocationHandle = 0;
    let address =
        core::ptr::without_provenance_mut::<c_void>(usize::try_from(range).expect("a 64-bit host"));
    // SAFETY: `held` is valid for the write, and `address` is mapped; the hold is released
    // once, below.
    let retained = unsafe { gpu.cuMemRetainAllocationHandle(&raw mut held, address) };
    assert_eq!(retained, OK);
    assert_eq!(held, allocation, "the allocation mapped at the address");

    // SAFETY: the hold came from the call above.
    let released = unsafe { gpu.always().cuMemRelease(held) };
    assert_eq!(released, OK);
    // SAFETY: the range is mapped, and no work names it.
    let unmapped = unsafe { gpu.always().cuMemUnmap(range, size) };
    assert_eq!(unmapped, OK);
    // SAFETY: the allocation is live and mapped nowhere, and it is not used again.
    let released = unsafe { gpu.always().cuMemRelease(allocation) };
    assert_eq!(released, OK);
    // SAFETY: the range is reserved, nothing is mapped in it, and it is not used again.
    let given_back = unsafe { gpu.always().cuMemAddressFree(range, size) };
    assert_eq!(given_back, OK);
}

#[test]
fn the_primary_context_is_held_and_given_back_and_each_failure_is_told_with_its_code() {
    let watch = Watch::family("cuda");
    let w = observed! { observer: watch.clone() };
    let gpu = match Contexts::resolve(&w) {
        Ok(gpu) => gpu,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libcuda.so.1 is not installed");
        }
        Err(other) => panic!("libcuda is installed and did not resolve: {other}"),
    };
    // SAFETY: `cuInit` takes 0.
    let started = unsafe { gpu.cuInit(0) };
    assert_eq!(started, OK);
    let Some(device) = names_and_addresses(&gpu) else {
        return absent("the driver lists no device");
    };

    let (mut flags, mut active): (c_uint, c_int) = (77, 77);
    // SAFETY: both out arguments are valid for their writes.
    let asked = unsafe { gpu.cuDevicePrimaryCtxGetState(device, &raw mut flags, &raw mut active) };
    assert_eq!(asked, OK);
    assert!(active == 0 || active == 1, "{active}");
    let mut context: abi::CUcontext = core::ptr::null_mut();
    // SAFETY: `context` is valid for the write; the hold is given back once, below.
    let retained = unsafe { gpu.cuDevicePrimaryCtxRetain(&raw mut context, device) };
    assert_eq!(retained, OK);
    // SAFETY: the context is held.
    let pushed = unsafe { gpu.cuCtxPushCurrent_v2(context) };
    assert_eq!(pushed, OK);
    let mut current: abi::CUcontext = core::ptr::null_mut();
    // SAFETY: `current` is valid for the write.
    let got = unsafe { gpu.cuCtxGetCurrent(&raw mut current) };
    assert_eq!((got, current), (OK, context));

    streams_and_events(&gpu);
    a_registration_twice(&gpu);
    memory_by_pieces(&gpu, device);
    what_a_refused_allocation_stores(&gpu);

    let mut popped: abi::CUcontext = core::ptr::null_mut();
    // SAFETY: `popped` is valid for the write, and the thread has a current context.
    let left = unsafe { gpu.always().cuCtxPopCurrent_v2(&raw mut popped) };
    assert_eq!((left, popped), (OK, context));
    // SAFETY: the device's primary context is held once by this test, and not used again.
    let released = unsafe { gpu.always().cuDevicePrimaryCtxRelease_v2(device) };
    assert_eq!(released, OK);

    // The wrong calls were made, answered by the library, and told as failures.
    let failed = |entry: &str| (watch.of(entry).entered, watch.of(entry).failed);
    assert_eq!(failed("cuda.cuGetErrorName"), (2, 1));
    assert_eq!(failed(cuEventElapsedTime::ENTRY), (1, 1));
    assert_eq!(failed(cuMemHostRegister_v2::ENTRY), (2, 1));
    assert_eq!(failed(cuMemHostUnregister::ENTRY), (2, 1));
    assert_eq!(watch.of(cuMemHostRegister_v2::ENTRY).refused, 0);
    // Nothing else failed, and what was made was unmade.
    let failures: u32 = watch.all().values().map(|seen| seen.failed).sum();
    assert_eq!(failed("cuda.cuMemAlloc_v2"), (1, 1));
    assert_eq!(failed("cuda.cuMemAllocManaged"), (2, 1));
    assert_eq!(failed("cuda.cuMemHostAlloc"), (1, 1));
    assert_eq!(failures, 7, "{:?}", watch.all());
    for (made, unmade) in [
        (cuMemAddressReserve::ENTRY, cuMemAddressFree::ENTRY),
        (cuMemMap::ENTRY, cuMemUnmap::ENTRY),
    ] {
        assert_eq!(watch.of(made), Seen::ONCE, "{made}");
        assert_eq!(watch.of(unmade), Seen::ONCE, "{unmade}");
    }
    // The allocation and the second hold on it, each released; the managed memory, freed.
    assert_eq!(watch.of(cuMemCreate::ENTRY), Seen::ONCE);
    assert_eq!(watch.of(cuMemRelease::ENTRY).succeeded, 2);
    assert_eq!(watch.of(cuMemFree_v2::ENTRY), Seen::ONCE);
    assert_eq!(
        watch.all().len(),
        35 + 2,
        "every entry of the table was called, and the two calls of binding: {:?}",
        watch.all()
    );
    assert!(watch.sites().is_empty(), "no call here was labelled");

    // With the driver started, a refusal is still only an answer: the range is not reserved.
    watch.reset();
    watch.refuse(cuMemAddressReserve::ENTRY, "OUT_OF_MEMORY");
    let mut range: abi::CUdeviceptr = 0x77;
    // SAFETY: `range` is valid for the write.
    let refused = unsafe { gpu.cuMemAddressReserve(&raw mut range, 1 << 21, 0, 0, 0) };
    assert_eq!((refused, range), (abi::CUresult::OUT_OF_MEMORY, 0x77));
    assert_eq!(watch.of(cuMemAddressReserve::ENTRY), Seen::REFUSED);
    let lines = watch.lines();
    let shown = lines.last().expect("the refused call was shown");
    assert!(
        shown.starts_with("cuda.cuMemAddressReserve ptr=0x")
            && shown.ends_with(" size=2097152 alignment=0 flags=0"),
        "{shown}"
    );
}
