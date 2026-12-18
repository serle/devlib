//! A consumer's programs against the core, under the stand-in types a consumer would import:
//! 1 a CUDA table, 2 two consumers of one library with one floor, 3 libibverbs and DPDK, 4 a copy
//! found in place, 5 the failure paths, 7 the doctor's report. A table read from a live Vulkan
//! device is `tests/vulkan.rs`'s.
//! The edits are marked `EDIT`: every row here is filed under this package (`devlib`), the
//! devices are this host's (its ConnectX RDMA device and a netdev it has), example 4's copy is put
//! in the process by a third party's `dlopen` rather than a static link, and example 7's report
//! names its libraries through one alias. Each example binds in a process of its own, and is
//! skipped, saying so, where its library or device is not on this host.
#![expect(dead_code, reason = "the examples declare entries they never call")]

use std::ffi::{c_int, c_uint, c_void};
use worldports::World;
use worldports_host::Host;

use devlib::__private::fixtures::harness;
use devlib::Version;

/// Whether `result` means the library is not on this host; says so if it does.
#[expect(
    clippy::print_stderr,
    reason = "a test says what it skipped, and what it found"
)]
fn absent<T>(example: &str, result: &Result<T, devlib::LoadError>) -> bool {
    match result {
        Err(e @ devlib::LoadError::NotOffered { symbol: None, .. }) => {
            eprintln!("skipped: example {example}: {e}");
            true
        }
        _ => false,
    }
}

// ---- example 1 (stand-ins first)
type CUresult = c_int;
type CUdeviceptr = u64;
type CUmemGenericAllocationHandle = u64;
#[repr(C)]
struct CUmemAllocationProp {
    _p: [u8; 0],
}
#[repr(C)]
#[derive(Clone, Copy)]
struct CUmemLocation {
    ty: c_int,
    id: c_int,
}
type CUstream = *mut c_void;
type CUgreenCtx = *mut c_void;
type CUdevResourceDesc = *mut c_void;
type CUdevice = c_int;
#[derive(Debug)]
enum AllocError {
    DriverTooOld {
        library: &'static str,
        found: String,
        required: String,
        capability: &'static str,
        consumer: &'static str,
    },
    NotOffered {
        what: String,
    },
    Cuda(CUresult),
}
mod errno_map {
    pub fn cuda(status: super::CUresult, _call: &str) -> Result<(), super::AllocError> {
        if status == 0 {
            Ok(())
        } else {
            Err(super::AllocError::Cuda(status))
        }
    }
}

/// The CUDA driver calls this crate makes.
#[devlib::table(
    library = devlib_cuda::Cuda,
    requires(
        "cuda:managed-location" = Version::number(12020),
        "cuda:host-numa"        = Version::number(12020),
    ),
)]
pub(crate) struct Driver {
    #[devlib(since = Version::number(4000))]
    cuMemHostRegister: unsafe extern "C" fn(*mut c_void, usize, c_uint) -> CUresult,
    #[devlib(since = Version::number(10020))]
    cuMemCreate: unsafe extern "C" fn(
        *mut CUmemGenericAllocationHandle,
        usize,
        *const CUmemAllocationProp,
        u64,
    ) -> CUresult,
    // the CUmemLocation entry: CUDA's getter returns the form the version asked at defines
    #[devlib(since = Version::number(12020))]
    cuMemPrefetchAsync:
        unsafe extern "C" fn(CUdeviceptr, usize, CUmemLocation, c_uint, CUstream) -> CUresult,
}

pub(crate) fn host_register(ptr: *mut c_void, len: usize, flags: c_uint) -> Result<(), AllocError> {
    let driver = Driver::resolve_by(&Host, harness::soon(&Host)).map_err(refusal)?; // &'static Driver: resolved at the first call; the same table, or refusal, after
    // SAFETY: `ptr..ptr+len` is a mapping this crate owns, and `flags` is a CU_MEMHOSTREGISTER_* set.
    let status = unsafe { (driver.cuMemHostRegister)(ptr, len, flags) };
    errno_map::cuda(status, "cuMemHostRegister")
}

// a private mapping: no devlib type or trait impl enters this crate's surface
fn refusal(e: devlib::LoadError) -> AllocError {
    match e {
        devlib::LoadError::DriverTooOld {
            library,
            found,
            required,
            capability,
            consumer,
        } => AllocError::DriverTooOld {
            library,
            found: found.to_string(),
            required: required.to_string(),
            capability,
            consumer,
        },
        // NotOffered, and a Mismatch: this host cannot offer the device
        _ => AllocError::NotOffered {
            what: e.to_string(),
        },
    }
}

#[test]
fn example_1() {
    if !harness::isolated("example_1", &[])
        || absent(
            "1",
            &devlib_cuda::Cuda::open_by(&Host, harness::soon(&Host)),
        )
    {
        return;
    }
    let mut page = vec![0u8; 4096];
    // A driver error (no context here) is the driver's answer; a refusal is devlib's.
    match host_register(page.as_mut_ptr().cast(), page.len(), 0) {
        Ok(()) | Err(AllocError::Cuda(_)) => {}
        Err(e) => panic!("example 1 refused: {e:?}"),
    }
}

// ---- example 2
#[devlib::table(library = devlib_cuda::Cuda, requires("cuda:green-ctx" = Version::number(12040)))]
pub(crate) struct Green {
    #[devlib(since = Version::number(12040))]
    cuGreenCtxCreate:
        unsafe extern "C" fn(*mut CUgreenCtx, CUdevResourceDesc, CUdevice, c_uint) -> CUresult,
}

fn example_2_body() -> Result<(), devlib::LoadError> {
    let green = Green::resolve_by(&Host, harness::soon(&Host))?; // `alloc`'s Driver resolved first, or not: the order changes nothing
    let a = devlib_cuda::Cuda::open_by(&Host, harness::soon(&Host))?; // &'static Binding<Cuda>: the one binding in the process
    let b = devlib_cuda::Cuda::open_by(&Host, harness::soon(&Host))?;
    assert!(std::ptr::eq(a, b)); // one dlopen (or the process's own copy), shared, never a second
    let row = a.floor().expect("rows are linked");
    assert_eq!(row.required, Version::number(12040)); // the union's maximum: planner's row, though alloc needs only 12020
    assert_eq!((row.consumer, row.capability), ("devlib", "cuda:green-ctx")); // EDIT: one package here, not `planner`
    let _ = green;
    Ok(())
}

#[test]
fn example_2() {
    if !harness::isolated("example_2", &[]) {
        return;
    }
    let outcome = example_2_body();
    if !absent("2", &outcome) {
        outcome.expect("example 2");
    }
}

// ---- example 3 (stand-ins first)
#[repr(C)]
struct ibv_pd {
    _p: [u8; 0],
}
#[repr(C)]
struct ibv_qp {
    _p: [u8; 0],
}
#[repr(C)]
struct ibv_qp_init_attr {
    _p: [u8; 0],
}
#[repr(C)]
struct ibv_qp_attr {
    _p: [u8; 0],
}
#[repr(C)]
struct ibv_mr {
    _p: [u8; 0],
}
#[repr(C)]
struct rte_eth_conf {
    _p: [u8; 0],
}
#[repr(C)]
struct rte_eth_rxconf {
    _p: [u8; 0],
}
#[repr(C)]
struct rte_mempool {
    _p: [u8; 0],
}
struct PortConfig {
    rdma_device: String,
}
struct Ports;
impl Ports {
    fn new(_: &Verbs, _: &Eth, _: &PortConfig) -> Self {
        Self
    }
}
#[derive(Debug)]
struct TransportError(devlib::LoadError);
impl From<devlib::LoadError> for TransportError {
    fn from(e: devlib::LoadError) -> Self {
        Self(e)
    }
}

#[devlib::table(
    library = devlib_ibverbs::Ibverbs,
    requires(
        "rdma:rc-qp"      = Version::node("IBVERBS_1.1"),
        "rdma:dmabuf-mr"  = Version::node("IBVERBS_1.12"),
        "rdma:dmabuf-gpu" = Version::release("44"),   // rdma-core's release, read from the library's file name
    ),
)]
pub(crate) struct Verbs {
    // libibverbs versions every symbol: each entry names its node, looked up with dlvsym
    #[devlib(node = "IBVERBS_1.1")]
    ibv_create_qp: unsafe extern "C" fn(*mut ibv_pd, *mut ibv_qp_init_attr) -> *mut ibv_qp,
    #[devlib(node = "IBVERBS_1.1")]
    ibv_modify_qp: unsafe extern "C" fn(*mut ibv_qp, *mut ibv_qp_attr, c_int) -> c_int,
    #[devlib(node = "IBVERBS_1.12")]
    ibv_reg_dmabuf_mr:
        unsafe extern "C" fn(*mut ibv_pd, u64, usize, u64, c_int, c_int) -> *mut ibv_mr,
}

#[devlib::table(library = devlib_dpdk::Dpdk)] // no row of its own: the ABI row, 25.11, is devlib's
pub(crate) struct Eth {
    rte_eth_dev_configure: unsafe extern "C" fn(u16, u16, u16, *const rte_eth_conf) -> c_int,
    rte_eth_rx_queue_setup: unsafe extern "C" fn(
        u16,
        u16,
        u16,
        c_uint,
        *const rte_eth_rxconf,
        *mut rte_mempool,
    ) -> c_int,
}

fn open_ports(w: &impl World, cfg: &PortConfig) -> Result<Ports, TransportError> {
    let verbs = Verbs::resolve(w)?; // binds libibverbs once, against the union's highest node and release
    devlib::Device::rdma(&cfg.rdma_device).check::<devlib_dpdk::Dpdk>(w)?; // ConnectX firmware, the mlx5 PMD's floor
    let eth = Eth::resolve(w)?; // binds librte_eal.so.26 and librte_ethdev.so.26
    Ok(Ports::new(verbs, eth, cfg))
}

#[test]
fn example_3() {
    if !harness::isolated("example_3", &[])
        || absent(
            "3",
            &devlib_ibverbs::Ibverbs::open_by(&Host, harness::soon(&Host)),
        )
        || absent(
            "3",
            &devlib_dpdk::Dpdk::open_by(&Host, harness::soon(&Host)),
        )
    {
        return;
    }
    // EDIT: this host's ConnectX, in place of `mlx5_0`.
    let Some(rdma_device) = connectx() else {
        eprintln!("skipped: example 3: no ConnectX RDMA device on this host");
        return;
    };
    let cfg = PortConfig { rdma_device };
    if let Err(e) = open_ports(&Host, &cfg) {
        panic!("example 3 refused: {}", e.0);
    }
}

/// This host's first ConnectX RDMA device, by PCI vendor.
fn connectx() -> Option<String> {
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/infiniband")
        .ok()?
        .flatten()
        .filter(|e| {
            std::fs::read_to_string(e.path().join("device/vendor"))
                .is_ok_and(|v| v.trim() == "0x15b3")
        })
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names.into_iter().next()
}

/// This host's first network interface backed by a device.
fn netdev() -> Option<String> {
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/net")
        .ok()?
        .flatten()
        .filter(|e| e.path().join("device").exists())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names.into_iter().next()
}

// ---- example 4
fn example_4_body() -> Result<(), devlib::LoadError> {
    let dpdk = devlib_dpdk::Dpdk::open_by(&Host, harness::soon(&Host))?;
    assert_eq!(dpdk.origin(), devlib::Origin::InProcess); // the copy the EAL was initialised in; no dlopen
    let row = dpdk.floor().expect("devlib's dpdk:abi row is linked"); // the same floor a dlopened copy would meet
    assert!(dpdk.version() >= row.required); // read through rte_version, as for a shared copy
    let eth = Eth::resolve_by(&Host, harness::soon(&Host))?; // every entry resolves from that copy
    let _ = eth;
    Ok(())
}

#[test]
fn example_4() {
    if !harness::isolated("example_4", &[]) {
        return;
    }
    // EDIT: a third party maps DPDK before devlib looks, as a static link and its EAL would.
    let mut held = Vec::new();
    for soname in ["librte_eal.so.26", "librte_ethdev.so.26"] {
        #[expect(clippy::disallowed_methods, reason = "a third party's copy of DPDK")]
        // SAFETY: DPDK's constructors register its drivers and touch no hardware.
        let opened = unsafe { libloading::Library::new(soname) };
        match opened {
            Ok(library) => held.push(library),
            Err(e) => {
                eprintln!("skipped: example 4: {soname} is not on this host ({e})");
                return;
            }
        }
    }
    example_4_body().expect("example 4");
    // The copies stay mapped for the life of the process.
    std::mem::forget(held);
}

// ---- example 5
#[derive(Debug)]
enum Refusal {
    Absent(&'static str),
    Broken {
        library: &'static str,
        symbol: &'static str,
    },
    Upgrade(String),
    Misplaced {
        library: &'static str,
        symbol: &'static str,
    },
    Release(String),
    Other(devlib::LoadError),
}

fn example_5_body() -> Result<&'static Driver, Refusal> {
    match Driver::resolve_by(&Host, harness::soon(&Host)) {
        Ok(api) => Ok(api),
        Err(devlib::LoadError::NotOffered {
            library,
            symbol: None,
        }) =>
        // libcuda.so.1 is not on this host: the device is absent. Install the driver, or run without it.
        {
            Err(Refusal::Absent(library))
        }
        Err(devlib::LoadError::NotOffered {
            library,
            symbol: Some(symbol),
        }) =>
        // the library is there but lacks an entry its floor guarantees: a partial or broken install
        {
            Err(Refusal::Broken { library, symbol })
        }
        Err(devlib::LoadError::DriverTooOld {
            library,
            found,
            required,
            capability,
            consumer,
        }) =>
        // e.g. "Cuda 12010 < 12020: alloc needs it for cuda:managed-location":
        // upgrade the driver; there is no fallback for an older one
        {
            Err(Refusal::Upgrade(format!(
                "{library} {found} < {required}: {consumer} needs it for {capability}"
            )))
        }
        Err(devlib::LoadError::Mismatch {
            library,
            symbol: Some(symbol),
            ..
        }) =>
        // a copy in the wrong place, naming the symbol or soname found there
        {
            Err(Refusal::Misplaced { library, symbol })
        }
        Err(devlib::LoadError::Mismatch {
            library,
            found,
            expected,
            ..
        }) =>
        // a version this build does not bind: install the matching release
        {
            Err(Refusal::Release(format!(
                "{library}: found {found}, this build binds {expected}"
            )))
        }
        Err(e) => Err(Refusal::Other(e)), // LoadError is #[non_exhaustive]
    }
}

#[test]
fn example_5() {
    if !harness::isolated("example_5", &[]) {
        return;
    }
    match example_5_body() {
        Ok(_) => {}
        Err(Refusal::Absent(library)) => eprintln!("skipped: example 5: {library} is absent"),
        Err(other) => panic!("example 5 refused: {other:?}"),
    }
}

// ---- example 7 (stand-ins first)
struct Deployment;
impl Deployment {
    fn uses(&self, library: &str) -> bool {
        matches!(library, "Cuda" | "Ibverbs" | "Dpdk")
    }
}

/// The libraries example 7's deployment reports: twelve families, each from its own crate.
type Shipped = (
    devlib_bpf::Bpf,
    devlib_cuda::Cuda,
    devlib_doca::Doca,
    devlib_dpdk::Dpdk,
    devlib_efvi::Efvi,
    devlib_ibverbs::Ibverbs,
    devlib_mlx5dv::Mlx5dv,
    devlib_nvml::Nvml,
    devlib_nvshmem::Nvshmem,
    devlib_opae::Opae,
    devlib_vulkan::Vulkan,
    devlib_xrt::Xrt,
);

#[test]
fn example_7() {
    if !harness::isolated("example_7", &[]) {
        return;
    }
    // Examples 1 to 3's tables, resolved first, so the report has consumers to name.
    let _ = (
        Driver::resolve_by(&Host, harness::soon(&Host)),
        Green::resolve_by(&Host, harness::soon(&Host)),
        Verbs::resolve_by(&Host, harness::soon(&Host)),
        Eth::resolve_by(&Host, harness::soon(&Host)),
    );
    let deployment = Deployment;
    let mut out = String::new();
    let mut refusals = Vec::new();
    for status in devlib::report::<Shipped>(&Host) {
        out.push_str(&format!("{status}\n")); // EDIT: println!, collected for one print below
        let setting = status.floor(); // Option<&'static Requirement>: None for a report-only library
        let union: &[devlib::Requirement] = status.rows(); // every row of every consumer linked in
        let resolved: &[&str] = status.resolved(); // consumers whose tables resolved so far
        // EDIT: the spec's nested `if` as one let chain (clippy::collapsible_if)
        if let Err(e) = status.outcome()
            && deployment.uses(status.library())
        {
            refusals.push(e);
        }
        if let Some(row) = setting {
            assert!(
                union.contains(row),
                "the row that sets the floor is in the union"
            );
        }
        assert!(resolved.iter().all(|c| *c == "devlib"), "one package here");
    }
    // EDIT: this host's devices, in place of `mlx5_0` and `ens2f0np0`.
    let devices: Vec<devlib::Device> = connectx()
        .map(|d| devlib::Device::rdma(&d))
        .into_iter()
        .chain(netdev().map(|n| devlib::Device::netdev(&n)))
        .collect();
    for device in &devices {
        out.push_str(&format!("{}\n", device.status::<devlib_dpdk::Dpdk>(&Host))); // the firmware rows of DPDK's route
    }
    eprintln!("{out}");
    assert!(
        refusals
            .iter()
            .all(|e| matches!(e, devlib::LoadError::NotOffered { symbol: None, .. })),
        "this deployment's libraries bind where present: {refusals:?}"
    );
}
