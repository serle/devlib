//! The owners on the real device: the primary context retained and counted, an allocation made
//! by pieces holding a count of it and undone whole, its dma-buf, the flush, and the order the
//! program drops them in mattering to nothing. Where the library or a device is absent, the
//! test says so and passes.

use devlib::LoadError;
use devlib::test_util::{Seen, Watch, absent};
use devlib_cuda::{Context, Location, NotEnded, VmmAllocation, VmmSpec, abi};
use worldports::World;
use worldports_host::observed;

/// The entries the owners call, and the copies the test checks the memory with.
#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:vmm" = devlib::Version::number(11070)))]
struct Owners {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceGetUuid_v2: _,
    cuDeviceGetAttribute: _,
    cuDevicePrimaryCtxRetain: _,
    cuDevicePrimaryCtxRelease_v2: _,
    cuCtxPushCurrent_v2: _,
    cuCtxPopCurrent_v2: _,
    cuMemGetAllocationGranularity: _,
    cuMemAddressReserve: _,
    cuMemAddressFree: _,
    cuMemCreate: _,
    cuMemRelease: _,
    cuMemMap: _,
    cuMemUnmap: _,
    cuMemSetAccess: _,
    cuMemGetHandleForAddressRange: _,
    cuMemcpyHtoD_v2: _,
    cuMemcpyDtoH_v2: _,
    cuFlushGPUDirectRDMAWrites: _,
}

const OK: abi::CUresult = abi::CUresult::SUCCESS;

fn resolve<W: World>(w: &W) -> Option<devlib_cuda::Bound<W, &'static Owners>> {
    match Owners::resolve(w) {
        Ok(gpu) => Some(gpu),
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            absent("libcuda.so.1 is not installed");
            None
        }
        Err(other) => panic!("libcuda is installed and did not resolve: {other}"),
    }
}

#[test]
fn a_context_is_released_by_its_last_count_and_an_allocation_holds_one() {
    let watch = Watch::family("cuda");
    let w = observed! { observer: watch.clone() };
    let Some(gpu) = resolve(&w) else { return };
    let context = match Context::primary(&gpu, 0) {
        Ok(context) => context,
        Err(e) if e.code() == abi::CUresult::NO_DEVICE => {
            return absent("the driver lists no device");
        }
        Err(e) => panic!("{e}"),
    };
    assert_ne!(context.uuid().0, [0; 16]);
    assert!(context.uuid().to_string().starts_with("GPU-"));

    // A device past the last is the lookup's refusal, named.
    let past = Context::primary(&gpu, 4096).expect_err("no such device");
    assert_eq!(
        (past.entry(), past.code()),
        ("cuda.cuDeviceGet", abi::CUresult::INVALID_DEVICE)
    );

    let spec = VmmSpec {
        size: 1,
        location: Location::Device,
        exportable: false,
        rdma: true,
    };
    let memory = VmmAllocation::new(&gpu, &context, spec).expect("an allocation");
    assert!(memory.len().is_power_of_two() && memory.len() >= 1 << 16);
    assert_eq!(context.counts(), 2, "the allocation holds a count");

    // The context's own release is refused while the allocation holds a count; it comes back.
    let context = match context.release() {
        Err(e) if matches!(e.error(), NotEnded::Shared) => e.into_owner(),
        other => panic!("{other:?}"),
    };
    // Dropped first, the context stays retained: the allocation's count holds it.
    drop(context);
    let written: Vec<u8> = (0..memory.len())
        .map(|i| i.to_le_bytes()[0] ^ 0x5a)
        .collect();
    {
        let _current = memory.context().current().expect("current");
        // SAFETY: the allocation holds `len` bytes, as `written` does.
        let copied =
            unsafe { gpu.cuMemcpyHtoD_v2(memory.ptr(), written.as_ptr().cast(), memory.len()) };
        assert_eq!(copied, OK);
        let mut read = vec![0_u8; memory.len()];
        // SAFETY: as above.
        let back =
            unsafe { gpu.cuMemcpyDtoH_v2(read.as_mut_ptr().cast(), memory.ptr(), memory.len()) };
        assert_eq!(back, OK);
        assert!(read == written, "the memory holds what was written");
    }
    let flushed = memory
        .context()
        .flush_rdma_writes(&gpu, abi::CUflushGPUDirectRDMAWritesScope::ALL_DEVICES);
    println!("owners: flush to all devices: {flushed:?}");

    let exported = memory.export_dma_buf(&gpu);
    match &exported {
        Ok(dma_buf) => assert_eq!(dma_buf.size(), memory.len()),
        Err(e) => println!("owners: no dma-buf: {e}"),
    }
    let len = memory.len();
    memory.free().expect("the allocation is undone");
    // The dma-buf holds the memory itself: dropping it after the free is sound.
    drop(exported);

    let count = |entry: &str| watch.of(&format!("cuda.{entry}"));
    for entry in ["cuMemUnmap", "cuMemRelease", "cuMemAddressFree"] {
        assert_eq!(count(entry), Seen::ONCE, "{entry}");
    }
    assert_eq!(count("cuDevicePrimaryCtxRetain"), Seen::ONCE);
    assert_eq!(
        count("cuDevicePrimaryCtxRelease_v2"),
        Seen::ONCE,
        "the allocation's free gave the last count back"
    );
    assert_eq!(
        count("cuCtxPushCurrent_v2").succeeded,
        count("cuCtxPopCurrent_v2").succeeded
    );
    println!(
        "owners: a context retained once and released by its last count, an allocation of {len} \
         bytes made, written, read and undone"
    );
}

#[test]
fn an_allocation_dropped_with_a_clone_out_is_undone_by_the_clone() {
    let watch = Watch::family("cuda");
    let w = observed! { observer: watch.clone() };
    let Some(gpu) = resolve(&w) else { return };
    let Ok(context) = Context::primary(&gpu, 0) else {
        return absent("the driver lists no device");
    };
    let spec = VmmSpec {
        size: 3 << 20,
        location: Location::Device,
        exportable: true,
        rdma: false,
    };
    let memory = VmmAllocation::new(&gpu, &context, spec).expect("an allocation");
    assert!(memory.len() >= 3 << 20);
    let clone = memory.clone();
    let memory = match memory.free() {
        Err(e) if matches!(e.error(), NotEnded::Shared) => e.into_owner(),
        other => panic!("{other:?}"),
    };
    drop(memory);
    assert_eq!(watch.of("cuda.cuMemUnmap").entered, 0);
    drop(context);
    drop(clone);
    assert_eq!(watch.of("cuda.cuMemUnmap"), Seen::ONCE);
    assert_eq!(watch.of("cuda.cuDevicePrimaryCtxRelease_v2"), Seen::ONCE);
    assert_eq!(watch.refused(), 0);
}
