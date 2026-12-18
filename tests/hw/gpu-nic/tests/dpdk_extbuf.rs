//! A probe, not a feature: can DPDK's `mlx5` driver receive into a GPU's memory through a pool
//! of external buffers? The design answers no on DPDK 25.11 (a `dpdk::Reach` of GPU memory is
//! `NotOffered`): the driver registers a pool's memory with the card by virtual address only
//! (`ibv_reg_mr`), and a `cuMemMap` address is registrable that way only through
//! `nvidia-peermem`, which the design refuses. This test measures it.
//!
//! It maps 4 MiB of device memory (`cuMemCreate` with RDMA allowed, `cuMemMap`), registers the
//! range with DPDK (`rte_extmem_register`, no IOVA table), cuts a pool of external buffers from
//! it (`rte_pktmbuf_pool_create_extbuf`), and starts a port with that pool on its receive
//! queue; then it asks the driver to map the range for the device (`rte_dev_dma_map`). It
//! prints what each step answered, and asserts that the card is never given the range: mlx5
//! registers a pool's memory with the card when the queue is set up (`mr_mempool_reg_en`, on
//! by default; for a pinned extbuf pool the external ranges themselves, by `ibv_reg_mr`), so a
//! port that starts with the pool was given the range, as is a range `rte_dev_dma_map` maps.
//! Both must be refused. So that a port refused for another reason does not pass for that, the
//! same port is first started over a pool of host memory, in a process of its own (a closed port
//! is gone from its EAL), and the refusal must be `rte_eth_dev_start`'s.
//!
//! Behind `test_hw`: run it behind one port of a cabled pair with DPDK's `mlx5` capabilities,
//!
//! ```text
//! DEVLIB_EXTBUF_PCI=0000:01:00.0 capsh --caps=cap_net_raw,cap_net_admin+eip -- -c "<the test binary> --nocapture"
//! ```
//!
//! Without the port named, a GPU or DPDK, it says so and passes.

#![cfg(feature = "test_hw")]

#[path = "../../../../crates/devlib-dpdk/tests/common/mod.rs"]
#[expect(
    dead_code,
    reason = "the dpdk tests' shared helpers: this test uses only the table and two of them"
)]
mod common;

use core::fmt;
use core::ops::Range;
use std::process::Command;
use std::{env, io};

use common::{Bound, dpdk, no_standard_input};
use devlib::LoadError;
use devlib::test_util::{Watch, absent};
use devlib_cuda::{Context, Location, VmmAllocation, VmmSpec};
use devlib_dpdk::{
    Eal, External, ExternalPoolSpec, Mempool, MempoolSpec, Port, PortSpec, RxQueue, TxQueue, abi,
};
use worldports::{Leak, Mapped, Mapping, World};
use worldports_host::observed;

/// The GPU's entries for one mapped allocation.
#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:vmm" = devlib::Version::number(11070)))]
struct Gpu {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceGetUuid_v2: _,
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
}

/// The bytes of device memory the pool is cut from.
const REGION: usize = 4 << 20;
/// The page size DPDK is told: the GPU's granularity.
const PAGE: usize = 2 << 20;
/// Each buffer's bytes, headroom included.
const ROOM: u16 = 2048 + 128;

/// A GPU range given to DPDK as external memory: it holds a count of the allocation, so the
/// range stays mapped on the GPU while DPDK's registration lives.
struct GpuRange<W: World>(VmmAllocation<W>);

impl<W: World> fmt::Debug for GpuRange<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("GpuRange").field(&self.0).finish()
    }
}

impl<W: World> Leak for GpuRange<W> {}

impl<W: World> Mapping for GpuRange<W> {
    fn as_ptr(&self) -> *mut u8 {
        // Never read through by the CPU: an address for the driver, with no provenance.
        core::ptr::without_provenance_mut(usize::try_from(self.0.ptr()).expect("a 64-bit address"))
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    unsafe fn zero(&self, _range: Range<usize>) {
        panic!("device memory: the CPU has no mapping of it");
    }
}

// SAFETY: the run is the allocation's mapping on the GPU, which the count held keeps mapped
// with its access until the last count goes; nothing here remaps or unmaps it.
unsafe impl<W: World> Mapped for GpuRange<W> {}

/// The test, and the variable that makes a run of it the control.
const TEST: &str = "the_mlx5_driver_is_never_given_a_gpu_range_as_a_pool_of_external_buffers";
const CONTROL: &str = "DEVLIB_EXTBUF_CONTROL";

fn start_eal<W: World>(d: &Bound<W>, pci: &str) -> Eal<W> {
    no_standard_input();
    let args = [
        "--in-memory",
        "--no-telemetry",
        "--lcores",
        "0",
        "-m",
        "512",
        "-a",
        pci,
        "--log-level",
        "pmd.common.mlx5:debug",
        "--log-level",
        "pmd.net.mlx5:info",
    ];
    // SAFETY: standard input is `/dev/null`, and no EAL is started in this process.
    unsafe { Eal::init(d, &args) }.expect("the EAL starts")
}

/// Port 0 started with `pool` on its receive queue; the entry that refused it, and why.
fn start<W: World>(
    d: &Bound<W>,
    eal: &Eal<W>,
    pool: &Mempool<W>,
) -> Result<Port<W>, (String, io::Error)> {
    let conf = abi::rte_eth_conf::default();
    let rx = [RxQueue {
        descriptors: 256,
        node: None,
        conf: None,
        pool,
        split: None,
    }];
    let tx = [TxQueue {
        descriptors: 256,
        node: None,
        conf: None,
    }];
    let spec = PortSpec {
        id: 0,
        conf: &conf,
        rx: &rx,
        tx: &tx,
    };
    // SAFETY: the EAL is this world's; nothing else touches the port; no conf holds a pointer.
    unsafe { Port::start(d, eal, spec) }.map_err(|e| (e.to_string(), e.into_parts().1))
}

/// The control: the same port, started the same way over a pool of host memory.
fn starts_over_host_memory<W: World>(w: &W, pci: &str) {
    let d = dpdk(w).expect("the parent resolved it");
    let eal = start_eal(&d, pci);
    let spec = MempoolSpec {
        name: c"devlib_host_control",
        packets: 1024,
        cache: 0,
        private: 0,
        room: ROOM,
        node: None,
    };
    let pool = Mempool::new(&d, &eal, spec).expect("a pool of host memory");
    let port = start(&d, &eal, &pool).expect("the port starts over host memory");
    println!("extbuf: control: the same port started over a pool of host memory");
    drop(port);
    drop(pool);
    eal.cleanup().expect("nothing holds the EAL");
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one probe, every step in the order it happens"
)]
fn the_mlx5_driver_is_never_given_a_gpu_range_as_a_pool_of_external_buffers() {
    let Ok(pci) = env::var("DEVLIB_EXTBUF_PCI") else {
        return absent("no mlx5 port named (DEVLIB_EXTBUF_PCI): run it beside a cabled port");
    };
    let watch = Watch::family("dpdk");
    let w = observed! { observer: watch.clone() };
    if env::var_os(CONTROL).is_some() {
        return starts_over_host_memory(&w, &pci);
    }
    let gpu = match Gpu::resolve(&w) {
        Ok(gpu) => gpu,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libcuda.so.1 is not installed");
        }
        Err(other) => panic!("libcuda is installed and did not resolve: {other}"),
    };
    let Some(d) = dpdk(&w) else { return };
    let control = Command::new(env::current_exe().expect("this binary"))
        .args([TEST, "--exact", "--nocapture"])
        .env(CONTROL, "1")
        .status()
        .expect("the control runs");
    assert!(control.success(), "the control failed: {control}");
    let context = match Context::primary(&gpu, 0) {
        Ok(context) => context,
        Err(e) => return absent(&format!("no GPU context: {e}")),
    };
    let _current = context.current().expect("the context is made current");
    let spec = VmmSpec {
        size: REGION,
        location: Location::Device,
        exportable: false,
        rdma: true,
    };
    let memory = VmmAllocation::new(&gpu, &context, spec).expect("device memory");
    println!(
        "extbuf: GPU range {:#x}, {} bytes (cuMemCreate, RDMA allowed)",
        memory.ptr(),
        memory.len()
    );

    let eal = start_eal(&d, &pci);

    let external = match External::register(&d, &eal, GpuRange(memory.clone()), PAGE) {
        Ok(external) => external,
        Err(e) => {
            println!(
                "extbuf: rte_extmem_register refused the GPU range: {}",
                e.error()
            );
            drop(eal);
            return;
        }
    };
    println!(
        "extbuf: rte_extmem_register took the range (iova {:#x})",
        external.iova()
    );
    let pool = match Mempool::over(
        &d,
        &external,
        ExternalPoolSpec {
            name: c"devlib_gpu_extbuf",
            packets: 1024,
            cache: 0,
            private: 0,
            room: ROOM,
            node: None,
        },
    ) {
        Ok(pool) => pool,
        Err(e) => {
            println!(
                "extbuf: the pool over the GPU range was refused: {}",
                e.error()
            );
            return;
        }
    };
    println!("extbuf: rte_pktmbuf_pool_create_extbuf cut 1024 buffers from the GPU range");

    let started = start(&d, &eal, &pool);
    let port = match started {
        Ok(port) => {
            println!("extbuf: the port started with the GPU pool on its receive queue");
            Some(port)
        }
        Err((entry, why)) => {
            println!("extbuf: the port with the GPU pool was refused: {entry}: {why}");
            assert_eq!(
                entry, "dpdk.rte_eth_dev_start failed",
                "the start registers the pool's memory: any other refusal is not the card's"
            );
            None
        }
    };
    let mapped = port.as_ref().map(|port| match external.dma_map(&d, port) {
        Ok(map) => {
            println!("extbuf: rte_dev_dma_map mapped the GPU range for the card");
            Some(map)
        }
        Err(e) => {
            println!(
                "extbuf: rte_dev_dma_map refused the GPU range: {}",
                e.into_io()
            );
            None
        }
    });
    let given = matches!(mapped, Some(Some(_)));
    let started = port.is_some();
    let refused_at = match (started, given) {
        (false, _) => "rte_eth_dev_start, which registers the queue's pool",
        (true, false) => "rte_dev_dma_map, after the port started with the pool",
        (true, true) => "nothing",
    };
    drop(mapped);
    drop(port);
    drop(pool);
    drop(external);
    eal.cleanup().expect("nothing holds the EAL");
    drop(memory);
    println!(
        "extbuf: port started: {started}; range mapped for the card: {given}; refused at \
         {refused_at}"
    );
    assert!(
        !started && !given,
        "the mlx5 driver was given a GPU range by address (a started port registered its pool's \
         memory; refused at {refused_at}): the design's NotOffered is wrong here"
    );
}
