//! The library on the real device, in a world whose observer is told every call: the driver
//! is started, the first device is asked about, a context is created on it, and in the context
//! a little device memory, a pinned page, a registered page, a stream and an event are made
//! and unmade. Each call is counted and labelled, each one that can be refused is refused in
//! turn, and after every run what was created was destroyed.
//!
//! No module is loaded and no kernel is launched. Where the library or a device is absent,
//! each test says so and passes.

use core::ffi::{c_int, c_void};

use devlib::LoadError;
use devlib::test_util::{Seen, Watch, absent};
use devlib_cuda::{
    Cuda, abi, codes, cuCtxCreate_v2, cuCtxDestroy_v2, cuEventCreate, cuEventDestroy_v2,
    cuGreenCtxCreate, cuInit, cuMemAlloc_v2, cuMemFree_v2, cuMemFreeHost, cuMemHostAlloc,
    cuMemHostRegister_v2, cuMemHostUnregister, cuStreamCreate, cuStreamDestroy_v2, cuStreamQuery,
};
use worldports::{Call, LibraryCall, LibraryCallExt, World};
use worldports_host::observed;

/// The entries the walk makes. The floor is the newest of them, the identifier's.
#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:walk" = devlib::Version::number(11040)))]
struct Walk {
    cuInit: _,
    cuDeviceGetCount: _,
    cuDeviceGet: _,
    cuDeviceGetAttribute: _,
    cuDeviceTotalMem_v2: _,
    cuDeviceGetUuid_v2: _,
    cuCtxCreate_v2: _,
    cuCtxDestroy_v2: _,
    cuCtxGetDevice: _,
    cuMemGetInfo_v2: _,
    cuMemAlloc_v2: _,
    cuMemFree_v2: _,
    cuMemHostAlloc: _,
    cuMemHostGetDevicePointer_v2: _,
    cuMemFreeHost: _,
    cuMemHostRegister_v2: _,
    cuMemHostUnregister: _,
    cuStreamCreate: _,
    cuStreamQuery: _,
    cuStreamDestroy_v2: _,
    cuEventCreate: _,
    cuEventQuery: _,
    cuEventDestroy_v2: _,
    /// From 12.4: absent from an older driver.
    cuGreenCtxCreate: Option<_>,
}

worldports::sites! {
    walk.context: call(devlib_cuda::cuCtxCreate_v2),
    walk.pin: call(devlib_cuda::cuMemHostRegister_v2),
    walk.unpin: call(devlib_cuda::cuMemHostUnregister),
}

type Bound<W> = devlib_cuda::Bound<W, &'static Walk>;

/// One page of the program's own memory, for the driver to pin.
#[repr(C, align(4096))]
struct Page([u8; 4096]);

/// Where a walk stopped: the entry, and what it answered.
#[derive(Debug, PartialEq, Eq)]
enum Stopped {
    /// The driver lists no device.
    NoDevice,
    /// The entry answered this.
    At(&'static str, abi::CUresult),
}

/// `Ok` for success, and where the walk stops for any other answer.
fn step<C: Call>(answer: abi::CUresult) -> Result<(), Stopped> {
    answer.ok().map_err(|code| Stopped::At(C::ENTRY, code))
}

/// What a completed walk learned.
#[derive(Debug)]
struct Walked {
    devices: c_int,
    memory: usize,
    processors: c_int,
    free: usize,
    mapped_at: abi::CUdeviceptr,
}

/// Starts the driver, asks about the first device, and makes and unmakes a context with a
/// little of everything in it. Whatever stops it, everything made up to there is unmade first.
fn walk<W: World>(gpu: &Bound<W>) -> Result<Walked, Stopped> {
    // SAFETY: `cuInit` takes 0.
    step::<cuInit>(unsafe { gpu.cuInit(0) })?;
    let mut devices: c_int = 0;
    // SAFETY: `devices` is valid for the write.
    let counted = unsafe { gpu.cuDeviceGetCount(&raw mut devices) };
    assert_eq!(counted, abi::CUresult::SUCCESS, "cuDeviceGetCount");
    if devices == 0 {
        return Err(Stopped::NoDevice);
    }
    let mut device = abi::CUdevice::INVALID;
    // SAFETY: `device` is valid for the write.
    let got = unsafe { gpu.cuDeviceGet(&raw mut device, 0) };
    assert_eq!(got, abi::CUresult::SUCCESS, "cuDeviceGet");
    let (mut memory, mut processors, mut uuid) = (0_usize, 0, abi::CUuuid::default());
    // SAFETY: `memory` is valid for the write, and `device` is the driver's.
    let sized = unsafe { gpu.cuDeviceTotalMem_v2(&raw mut memory, device) };
    let attribute = abi::CUdevice_attribute::MULTIPROCESSOR_COUNT;
    // SAFETY: `processors` is valid for the write, and `device` is the driver's.
    let counted = unsafe { gpu.cuDeviceGetAttribute(&raw mut processors, attribute, device) };
    // SAFETY: `uuid` is valid for the write, and `device` is the driver's.
    let named = unsafe { gpu.cuDeviceGetUuid_v2(&raw mut uuid, device) };
    assert_eq!(
        [sized, counted, named],
        [abi::CUresult::SUCCESS; 3],
        "the device's facts"
    );
    assert_ne!(uuid.bytes, [0; 16], "the device has an identifier");

    let mut context: abi::CUcontext = core::ptr::null_mut();
    // SAFETY: `context` is valid for the write; the context is destroyed once, below.
    let created = unsafe {
        gpu.at(sites::CONTEXT)
            .cuCtxCreate_v2(&raw mut context, 0, device)
    };
    step::<cuCtxCreate_v2>(created)?;
    let walked = in_context(gpu, device);
    // SAFETY: the context came from the call above, everything made in it is gone, and it is
    // not used again.
    let destroyed = unsafe { gpu.always().cuCtxDestroy_v2(context) };
    assert_eq!(destroyed, abi::CUresult::SUCCESS, "cuCtxDestroy_v2");
    let (free, mapped_at) = walked?;
    Ok(Walked {
        devices,
        memory,
        processors,
        free,
        mapped_at,
    })
}

/// The part of the walk in a current context: the device's free memory, and where the device
/// addresses the pinned page.
fn in_context<W: World>(
    gpu: &Bound<W>,
    device: abi::CUdevice,
) -> Result<(usize, abi::CUdeviceptr), Stopped> {
    let mut current = abi::CUdevice::INVALID;
    let (mut free, mut total) = (0_usize, 0_usize);
    // SAFETY: `current` is valid for the write, and a context is current.
    let on = unsafe { gpu.cuCtxGetDevice(&raw mut current) };
    // SAFETY: both out arguments are valid for their writes, and a context is current.
    let room = unsafe { gpu.cuMemGetInfo_v2(&raw mut free, &raw mut total) };
    assert_eq!(
        [on, room],
        [abi::CUresult::SUCCESS; 2],
        "the context's facts"
    );
    assert_eq!(
        current, device,
        "the context is on the device it was made on"
    );
    assert!(free <= total, "{free} free of {total}");
    device_memory(gpu)?;
    let mapped_at = pinned_memory(gpu)?;
    registered_memory(gpu)?;
    a_stream(gpu)?;
    an_event(gpu)?;
    Ok((free, mapped_at))
}

fn device_memory<W: World>(gpu: &Bound<W>) -> Result<(), Stopped> {
    let mut dptr: abi::CUdeviceptr = 0xdead;
    // SAFETY: `dptr` is valid for the write; the memory is freed once, below.
    let allocated = unsafe { gpu.cuMemAlloc_v2(&raw mut dptr, 4096) };
    if allocated != abi::CUresult::SUCCESS {
        assert_eq!(dptr, 0, "a failed allocation stores no address");
    }
    step::<cuMemAlloc_v2>(allocated)?;
    assert_ne!(dptr, 0);
    // SAFETY: the memory came from the call above, no work names it, and it is not used again.
    let freed = unsafe { gpu.always().cuMemFree_v2(dptr) };
    assert_eq!(freed, abi::CUresult::SUCCESS, "cuMemFree_v2");
    Ok(())
}

fn pinned_memory<W: World>(gpu: &Bound<W>) -> Result<abi::CUdeviceptr, Stopped> {
    let mut page: *mut c_void = core::ptr::dangling_mut();
    let flags = abi::MemHostAllocFlags::DEVICEMAP.bits();
    // SAFETY: `page` is valid for the write; the memory is freed once, below.
    let allocated = unsafe { gpu.cuMemHostAlloc(&raw mut page, 4096, flags) };
    if allocated != abi::CUresult::SUCCESS {
        assert!(page.is_null(), "a failed allocation stores no address");
    }
    step::<cuMemHostAlloc>(allocated)?;
    // SAFETY: the driver answered 4096 bytes of host memory, which the host may write.
    unsafe { page.cast::<u8>().write_bytes(0x5a, 4096) };
    let mut mapped_at: abi::CUdeviceptr = 0;
    // SAFETY: `mapped_at` is valid for the write, and `page` was allocated with `DEVICEMAP`.
    let mapped = unsafe { gpu.cuMemHostGetDevicePointer_v2(&raw mut mapped_at, page, 0) };
    // SAFETY: the page came from `cuMemHostAlloc`, no work names it, and it is not used again.
    let freed = unsafe { gpu.always().cuMemFreeHost(page) };
    assert_eq!(freed, abi::CUresult::SUCCESS, "cuMemFreeHost");
    assert_eq!(
        mapped,
        abi::CUresult::SUCCESS,
        "cuMemHostGetDevicePointer_v2"
    );
    assert_ne!(mapped_at, 0);
    Ok(mapped_at)
}

fn registered_memory<W: World>(gpu: &Bound<W>) -> Result<(), Stopped> {
    let mut page = Box::new(Page([0; 4096]));
    let at = (&raw mut *page).cast::<c_void>();
    // SAFETY: the page is the program's own and outlives the registration, undone below.
    let registered = unsafe { gpu.at(sites::PIN).cuMemHostRegister_v2(at, 4096, 0) };
    step::<cuMemHostRegister_v2>(registered)?;
    // SAFETY: the page is registered, and no work names it.
    let undone = unsafe { gpu.at(sites::UNPIN).always().cuMemHostUnregister(at) };
    assert_eq!(undone, abi::CUresult::SUCCESS, "cuMemHostUnregister");
    drop(page);
    Ok(())
}

fn a_stream<W: World>(gpu: &Bound<W>) -> Result<(), Stopped> {
    let mut stream: abi::CUstream = core::ptr::null_mut();
    let flags = abi::CUstream_flags::NON_BLOCKING.bits();
    // SAFETY: `stream` is valid for the write; the stream is destroyed once, below.
    let created = unsafe { gpu.cuStreamCreate(&raw mut stream, flags) };
    step::<cuStreamCreate>(created)?;
    // SAFETY: the stream is live.
    let empty = unsafe { gpu.cuStreamQuery(stream) };
    // SAFETY: the stream is live, nothing is queued on it, and it is not used again.
    let destroyed = unsafe { gpu.always().cuStreamDestroy_v2(stream) };
    assert_eq!(destroyed, abi::CUresult::SUCCESS, "cuStreamDestroy_v2");
    assert_eq!(
        empty,
        abi::CUresult::SUCCESS,
        "a stream nothing was queued on is empty"
    );
    Ok(())
}

fn an_event<W: World>(gpu: &Bound<W>) -> Result<(), Stopped> {
    let mut event: abi::CUevent = core::ptr::null_mut();
    let flags = abi::CUevent_flags::DISABLE_TIMING.bits();
    // SAFETY: `event` is valid for the write; the event is destroyed once, below.
    let created = unsafe { gpu.cuEventCreate(&raw mut event, flags) };
    step::<cuEventCreate>(created)?;
    // SAFETY: the event is live.
    let complete = unsafe { gpu.cuEventQuery(event) };
    // SAFETY: the event is live, and it is not used again.
    let destroyed = unsafe { gpu.always().cuEventDestroy_v2(event) };
    assert_eq!(destroyed, abi::CUresult::SUCCESS, "cuEventDestroy_v2");
    assert_eq!(
        complete,
        abi::CUresult::SUCCESS,
        "an event never recorded is complete"
    );
    Ok(())
}

/// The table in `w`; `None`, said once, where this machine has no driver.
fn gpu<W: World>(w: &W) -> Option<Bound<W>> {
    match Walk::resolve(w) {
        Ok(gpu) => Some(gpu),
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            absent("libcuda.so.1 is not installed");
            None
        }
        Err(other) => panic!("libcuda is installed and did not resolve: {other}"),
    }
}

/// Everything created was destroyed: each creating entry succeeded as often as its destroying
/// entry did, and no destroying entry failed.
fn assert_nothing_leaks(watch: &Watch) {
    for (made, unmade) in [
        (cuCtxCreate_v2::ENTRY, cuCtxDestroy_v2::ENTRY),
        (cuMemAlloc_v2::ENTRY, cuMemFree_v2::ENTRY),
        (cuMemHostAlloc::ENTRY, cuMemFreeHost::ENTRY),
        (cuMemHostRegister_v2::ENTRY, cuMemHostUnregister::ENTRY),
        (cuStreamCreate::ENTRY, cuStreamDestroy_v2::ENTRY),
        (cuEventCreate::ENTRY, cuEventDestroy_v2::ENTRY),
    ] {
        assert_eq!(
            watch.of(made).succeeded,
            watch.of(unmade).succeeded,
            "{made} against {unmade}"
        );
        assert_eq!(watch.of(unmade).failed, 0, "{unmade} failed");
    }
}

/// The entries the walk calls, each once.
const WALKED: [&str; 23] = [
    "cuInit",
    "cuDeviceGetCount",
    "cuDeviceGet",
    "cuDeviceGetAttribute",
    "cuDeviceTotalMem_v2",
    "cuDeviceGetUuid_v2",
    "cuCtxCreate_v2",
    "cuCtxDestroy_v2",
    "cuCtxGetDevice",
    "cuMemGetInfo_v2",
    "cuMemAlloc_v2",
    "cuMemFree_v2",
    "cuMemHostAlloc",
    "cuMemHostGetDevicePointer_v2",
    "cuMemFreeHost",
    "cuMemHostRegister_v2",
    "cuMemHostUnregister",
    "cuStreamCreate",
    "cuStreamQuery",
    "cuStreamDestroy_v2",
    "cuEventCreate",
    "cuEventQuery",
    "cuEventDestroy_v2",
];

#[test]
fn a_walk_of_the_device_is_told_call_by_call_and_leaves_nothing() {
    let watch = Watch::family("cuda");
    let w = observed! { observer: watch.clone() };
    let Some(gpu) = gpu(&w) else { return };
    // Binding the library asked the getter for each of the table's 24 entries, and read the
    // driver's version once: world calls too, and nothing else was called yet.
    assert_eq!(watch.of("cuda.cuGetProcAddress_v2").succeeded, 24);
    assert_eq!(watch.of("cuda.cuDriverGetVersion"), Seen::ONCE);
    assert_eq!(watch.all().len(), 2, "{:?}", watch.all());
    let walked = match walk(&gpu) {
        Ok(walked) => walked,
        Err(Stopped::NoDevice) => return absent("the driver lists no device"),
        Err(other) => panic!("the walk stopped: {other:?}"),
    };
    assert!(
        walked.devices >= 1 && walked.memory > 1 << 30 && walked.processors >= 1,
        "{walked:?}"
    );
    assert!(walked.free > 0 && walked.mapped_at != 0, "{walked:?}");
    for entry in Cuda::ENTRIES {
        let seen = watch.of(&format!("cuda.{entry}"));
        if WALKED.contains(entry) {
            assert_eq!(seen, Seen::ONCE, "{entry}");
        } else {
            assert_eq!(seen, Seen::default(), "{entry} was not called");
        }
    }
    assert_eq!(
        watch.sites(),
        [
            ("walk.context", "cuda.cuCtxCreate_v2"),
            ("walk.pin", "cuda.cuMemHostRegister_v2"),
            ("walk.unpin", "cuda.cuMemHostUnregister"),
        ]
    );
    // The observer is shown each call's arguments by name: integers as numbers, pointers as
    // addresses.
    let lines = watch.lines();
    assert!(
        lines.iter().any(|l| l == "cuda.cuInit Flags=0"),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("cuda.cuMemAlloc_v2 dptr=0x") && l.ends_with(" bytesize=4096")),
        "{lines:?}"
    );
    assert_nothing_leaks(&watch);
}

#[test]
fn each_refusable_call_of_the_walk_refused_gives_its_code_and_leaks_nothing() {
    let cases = [
        (cuInit::ENTRY, "NO_DEVICE", abi::CUresult::NO_DEVICE),
        (
            cuCtxCreate_v2::ENTRY,
            "OUT_OF_MEMORY",
            abi::CUresult::OUT_OF_MEMORY,
        ),
        (
            cuMemAlloc_v2::ENTRY,
            "OUT_OF_MEMORY",
            abi::CUresult::OUT_OF_MEMORY,
        ),
        (
            cuMemHostAlloc::ENTRY,
            "OUT_OF_MEMORY",
            abi::CUresult::OUT_OF_MEMORY,
        ),
        (
            cuMemHostRegister_v2::ENTRY,
            "OUT_OF_MEMORY",
            abi::CUresult::OUT_OF_MEMORY,
        ),
        (
            cuStreamCreate::ENTRY,
            "OUT_OF_MEMORY",
            abi::CUresult::OUT_OF_MEMORY,
        ),
        (
            cuEventCreate::ENTRY,
            "OUT_OF_MEMORY",
            abi::CUresult::OUT_OF_MEMORY,
        ),
    ];
    let watch = Watch::family("cuda");
    let w = observed! { observer: watch.clone() };
    let Some(gpu) = gpu(&w) else { return };
    for (entry, code, answer) in cases {
        watch.reset();
        watch.refuse(entry, code);
        match walk(&gpu) {
            Err(Stopped::NoDevice) => return absent("the driver lists no device"),
            stopped => assert_eq!(
                stopped.err(),
                Some(Stopped::At(entry, answer)),
                "{entry} refused with {code}"
            ),
        }
        assert_eq!(
            watch.of(entry),
            Seen::REFUSED,
            "{entry}: told once, refused, and the function itself never called"
        );
        assert_nothing_leaks(&watch);
    }
}

#[test]
fn not_ready_is_news_and_what_undoes_a_step_cannot_be_refused() {
    fn codes<C: LibraryCall>() -> Vec<&'static str> {
        C::CODES.iter().map(|code| code.0).collect()
    }
    // "Not yet" is an answer: the observer is told the call succeeded, and a test cannot ask
    // for it as a failure.
    assert_eq!(cuStreamQuery::failure(&abi::CUresult::NOT_READY), None);
    assert_eq!(
        cuStreamQuery::failure(&abi::CUresult::ILLEGAL_ADDRESS),
        Some(codes::ILLEGAL_ADDRESS)
    );
    assert!(codes::<cuStreamQuery>().is_empty());
    // An error of earlier work is listed, and is no code a test may ask for.
    assert_eq!(cuStreamQuery::ASYNC_ERRORS.len(), 11);
    assert!(cuStreamQuery::ASYNC_ERRORS.contains(&("ILLEGAL_ADDRESS", codes::ILLEGAL_ADDRESS)));
    assert!(cuInit::ASYNC_ERRORS.is_empty());
    // What undoes a step cannot be refused: a test that tried would leak what the step made.
    assert!(codes::<cuCtxDestroy_v2>().is_empty());
    assert!(codes::<cuMemFree_v2>().is_empty());
    assert!(codes::<cuMemFreeHost>().is_empty());
    assert!(codes::<cuMemHostUnregister>().is_empty());
    assert!(codes::<cuStreamDestroy_v2>().is_empty());
    assert!(codes::<cuEventDestroy_v2>().is_empty());
    // A free waits for every stream of its context; destroying a stream waits for nothing.
    let waits = [
        cuCtxDestroy_v2::MAY_WAIT,
        cuMemFree_v2::MAY_WAIT,
        cuStreamDestroy_v2::MAY_WAIT,
    ];
    assert_eq!(waits, [true, true, false]);
}

#[test]
fn an_entry_a_table_may_lack_is_asked_for_and_one_entry_is_kept_for_a_drop() {
    let watch = Watch::family("cuda");
    let w = observed! { observer: watch.clone() };
    let Some(gpu) = gpu(&w) else { return };
    let driver = Cuda::open(&w).expect("resolved above").version();
    // Green contexts came with 12.4: an older driver answers `None` here.
    let newer = gpu.offered::<cuGreenCtxCreate>();
    assert_eq!(
        newer.is_some(),
        driver >= devlib::Version::number(12040),
        "the driver is at {driver:?}"
    );
    // What an owner keeps for its drop: one entry and the world, the size of one pointer here.
    let free = gpu.only::<cuMemFree_v2>();
    assert_eq!(size_of_val(&free), size_of::<usize>() + size_of_val(&w));
    assert_eq!(
        watch.of("cuda.cuMemFree_v2"),
        Seen::default(),
        "nothing was called"
    );
}
