//! A probe, not a feature: can a device pin the memory of a BPF array map? The sharing design's
//! rule is that no device reaches a map; its kind's pin column waits on this measurement. An
//! array declared `BPF_F_MMAPABLE` is vmalloc pages the kernel inserts into the process's
//! mapping one by one (`vm_insert_page`), so a long-term pin of the mapping may succeed.
//!
//! It loads the fixture of devlib-bpf's memory test, maps its array `stats` (one page), and asks
//! two pinning registrations of the mapping: the GPU's (`cuMemHostRegister`, device-mapped),
//! and, where a port is named, the card's (`ibv_reg_mr`, local write). Where the GPU's is
//! accepted, the GPU writes a value into the page (`cuMemcpyHtoD` to the device's address of
//! it), and the map's own lookup reads it back. It prints each answer.
//!
//! Loading a program needs `CAP_BPF` and `CAP_NET_ADMIN`; run it behind one port of a cabled pair:
//!
//! ```text
//! DEVLIB_PIN_RDMA=mlx5_0 capsh --caps=cap_bpf,cap_net_admin+eip -- -c "<the test binary> --nocapture"
//! ```
//!
//! Without `DEVLIB_PIN_RDMA`, a GPU, or the right to load, it says so and passes.

#![cfg(feature = "test_hw")]

#[path = "../../../../crates/devlib-bpf/tests/common/mod.rs"]
mod common;

use core::ffi::c_void;
use std::env;

use common::{SHARED, bpf};
use devlib::LoadError;
use devlib::test_util::{Watch, absent};
use devlib_bpf::{Object, ObjectSpec};
use devlib_cuda::{Context, abi as cuda};
use devlib_ibverbs::abi::ibv_access_flags as access;
use devlib_ibverbs::{Mr, MrSpec, Pd, Range};
use worldports_host::observed;

/// The GPU's entries for a host registration.
#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:host-register" = devlib::Version::number(11070)))]
struct Gpu {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceGetUuid_v2: _,
    cuDevicePrimaryCtxRetain: _,
    cuDevicePrimaryCtxRelease_v2: _,
    cuCtxPushCurrent_v2: _,
    cuCtxPopCurrent_v2: _,
    cuMemHostRegister_v2: _,
    cuMemHostUnregister: _,
    cuMemHostGetDevicePointer_v2: _,
    cuMemcpyHtoD_v2: _,
}

/// The card's entries for a host registration.
#[devlib::table(library = devlib_ibverbs::Ibverbs)]
struct Verbs {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
    ibv_alloc_pd: _,
    ibv_dealloc_pd: _,
    ibv_reg_mr: _,
    ibv_reg_mr_iova2: Option<_>,
    ibv_reg_dmabuf_mr: Option<_>,
    ibv_dereg_mr: _,
}

const OK: cuda::CUresult = cuda::CUresult::SUCCESS;
/// `CU_MEMHOSTREGISTER_DEVICEMAP`: the GPU is given an address of the range.
const DEVICEMAP: u32 = 0x02;
/// The value the GPU writes, and the array's index it writes it at.
const VALUE: u64 = 0x00c0_ffee_5a5a_1234;
const INDEX: u32 = 2;

#[test]
fn a_bpf_array_map_s_pages_are_offered_to_a_pinning_registration() {
    let Ok(device) = env::var("DEVLIB_PIN_RDMA") else {
        return absent("no port named (DEVLIB_PIN_RDMA): run it beside a cabled port, with bpf");
    };
    let w = observed! { observer: Watch::family("bpf") };
    let Some(b) = bpf(&w) else { return };
    let spec = ObjectSpec {
        bytes: SHARED,
        name: Some(c"shared"),
        sizes: &[],
        log: None,
    };
    // SAFETY: a committed fixture.
    let object = match unsafe { Object::new(&b, spec) } {
        Ok(object) => object,
        Err(e) => return absent(&format!("the fixture does not load here: {e}")),
    };
    let stats = object
        .map_memory(&b, c"stats")
        .expect("a mappable array maps");
    let map = object.map(&b, c"stats").expect("the map");
    let (at, len) = (stats.as_ptr(), stats.len());
    println!("pin: the array `stats` is mapped at {at:p}, {len} bytes");

    // The GPU's pin.
    let gpu = match Gpu::resolve(&w) {
        Ok(gpu) => Some(gpu),
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            absent("libcuda.so.1 is not installed");
            None
        }
        Err(other) => panic!("libcuda is installed and did not resolve: {other}"),
    };
    let context = gpu.as_ref().and_then(|gpu| Context::primary(gpu, 0).ok());
    let gpu_pinned = match (&gpu, &context) {
        (Some(gpu), Some(context)) => {
            let _current = context.current().expect("the context is made current");
            // SAFETY: the range is mapped while `stats` lives, which outlives the
            // registration (unregistered below).
            let code = unsafe { gpu.cuMemHostRegister_v2(at.as_ptr().cast(), len, DEVICEMAP) };
            println!("pin: cuMemHostRegister(DEVICEMAP) of the map's page answered {code:?}");
            if code == OK {
                let mut on_gpu: cuda::CUdeviceptr = 0;
                // SAFETY: the range is registered; `on_gpu` is valid for the write.
                let code = unsafe {
                    gpu.cuMemHostGetDevicePointer_v2(&raw mut on_gpu, at.as_ptr().cast(), 0)
                };
                assert_eq!(code, OK, "a registered range has a device address");
                let value = VALUE;
                // SAFETY: the device address names the registered page, and the copy is 8
                // bytes inside it; the copy is synchronous.
                let code = unsafe {
                    gpu.cuMemcpyHtoD_v2(
                        on_gpu + u64::from(INDEX) * 8,
                        (&raw const value).cast::<c_void>(),
                        8,
                    )
                };
                assert_eq!(code, OK, "the GPU writes the page");
                let mut read = [0; 8];
                assert!(
                    map.lookup(&b, &INDEX.to_ne_bytes(), &mut read)
                        .expect("a read")
                );
                let seen = u64::from_ne_bytes(read);
                println!(
                    "pin: the GPU wrote {VALUE:#x} at {on_gpu:#x}; the map's lookup reads {seen:#x}"
                );
                assert_eq!(seen, VALUE, "the GPU's write is the map's value");
                // SAFETY: registered above, and nothing of the GPU's is using it.
                let code = unsafe { gpu.cuMemHostUnregister(at.as_ptr().cast()) };
                assert_eq!(code, OK);
            }
            Some(code == OK)
        }
        _ => {
            absent("no GPU context");
            None
        }
    };

    // The card's pin.
    let verbs = Verbs::resolve(&w).expect("libibverbs resolves");
    let pd = Pd::open(&verbs, &device).unwrap_or_else(|e| panic!("{device}: {e}"));
    let spec = MrSpec {
        pd: &pd,
        range: Range::Host {
            addr: at.cast(),
            len,
        },
        access: access::LOCAL_WRITE,
        iova: None,
    };
    // SAFETY: the range is mapped while `stats` lives, which outlives the registration
    // (dropped below, before `stats`).
    let card_pinned = match unsafe { Mr::<_>::register(&verbs, spec) } {
        Ok(mr) => {
            println!("pin: ibv_reg_mr(LOCAL_WRITE) of the map's page on {device} succeeded");
            drop(mr);
            true
        }
        Err(e) => {
            println!(
                "pin: ibv_reg_mr(LOCAL_WRITE) of the map's page on {device} refused: {}",
                e.error()
            );
            false
        }
    };
    drop(pd);
    drop(stats);
    drop(object);
    println!("pin: GPU pinned: {gpu_pinned:?}; card pinned: {card_pinned}");
}
