//! The families in one program, under one world: libibverbs, the CUDA driver, DPDK, SPDK
//! and libbpf are each opened and each called once, and the world's one observer is told
//! every call of all five, by its entry and by the site that labels it.
//!
//! It lists the RDMA devices, starts the CUDA driver, asks DPDK how many lcores run, asks
//! SPDK who started the EAL and asks libbpf what the loopback interface has attached: no
//! device is opened, no context is made, the EAL is not started and no program is loaded.
//! Where a library is absent
//! the test says so and goes on with the others.

use core::ffi::c_int;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use devlib::{LoadError, Version};
use devlib_cuda::abi::CUresult;
use worldports::{Verdict, World};
use worldports_host::{Ended, Observer, TypedCall, observed};

/// What the program asks of libibverbs.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("joint:rdma" = Version::node("IBVERBS_1.1")))]
struct Rdma {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
}

/// What it asks of the CUDA driver.
#[devlib::table(library = devlib_cuda::Cuda, requires("joint:gpu" = Version::number(11040)))]
struct Gpu {
    cuInit: _,
}

/// What it asks of SPDK.
#[devlib::table(library = devlib_spdk::Spdk)]
struct Storage {
    spdk_env_dpdk_external_init: _,
}

/// What it asks of DPDK.
#[devlib::table(library = devlib_dpdk::Dpdk)]
struct Net {
    rte_lcore_count: _,
}

/// What it asks of libbpf.
#[devlib::table(library = devlib_bpf::Bpf)]
struct Programs {
    bpf_xdp_query: _,
}

worldports::sites! {
    joint.rdma: call(devlib_ibverbs::ibv_get_device_list),
    joint.gpu: call(devlib_cuda::cuInit),
    joint.net: call(devlib_dpdk::rte_lcore_count),
    joint.storage: call(devlib_spdk::spdk_env_dpdk_external_init),
    joint.programs: call(devlib_bpf::bpf_xdp_query),
}

/// What the observer saw of one entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Seen {
    entered: u32,
    succeeded: u32,
    failed: u32,
}

impl Seen {
    const ONCE: Self = Self {
        entered: 1,
        succeeded: 1,
        failed: 0,
    };
}

/// Counts every call of the families by its entry, and keeps each labelled call's site.
#[derive(Default)]
struct Watch {
    seen: Mutex<BTreeMap<&'static str, Seen>>,
    sites: Mutex<Vec<(&'static str, &'static str)>>,
}

impl Watch {
    fn note(&self, entry: &'static str, how: impl FnOnce(&mut Seen)) {
        if ["ibverbs.", "cuda.", "dpdk.", "spdk.", "bpf."]
            .iter()
            .any(|family| entry.starts_with(family))
        {
            let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
            how(seen.entry(entry).or_default());
        }
    }

    /// What was seen of the entries of `family`, by entry.
    fn of(&self, family: &str) -> Vec<(&'static str, Seen)> {
        let seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.iter()
            .filter(|(entry, _)| entry.starts_with(family))
            .map(|(entry, seen)| (*entry, *seen))
            .collect()
    }
}

impl Observer for Watch {
    fn enter(&self, call: &TypedCall<'_>) -> Verdict {
        self.note(call.entry(), |seen| seen.entered += 1);
        Verdict::Run
    }

    fn leave(&self, call: &TypedCall<'_>, end: Ended) {
        self.note(call.entry(), |seen| match end {
            Ended::Ok => seen.succeeded += 1,
            _ => seen.failed += 1,
        });
    }

    fn enter_site(&self, site: &'static str, entry: &'static str) {
        let mut sites = self.sites.lock().unwrap_or_else(PoisonError::into_inner);
        sites.push((site, entry));
    }
}

/// A family's table in `w`; `None`, said once, where this machine lacks the library.
fn resolved<T>(table: Result<T, LoadError>, library: &str) -> Option<T> {
    match table {
        Ok(table) => Some(table),
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            absent(library);
            None
        }
        Err(other) => panic!("{library} is installed and did not resolve: {other}"),
    }
}

#[expect(clippy::print_stderr, reason = "a test says what it skipped")]
fn absent(library: &str) {
    eprintln!("skipped: {library} is not installed");
}

/// Lists the RDMA devices and frees the list: how many there are.
fn rdma_devices<W: World>(w: &W) -> Option<c_int> {
    let rdma = resolved(Rdma::resolve(w), "libibverbs.so.1")?;
    let mut devices: c_int = -1;
    // SAFETY: `devices` is valid for the write; the list is freed once, below.
    let list = unsafe { rdma.at(sites::RDMA).ibv_get_device_list(&raw mut devices) };
    assert!(!list.is_null(), "ibv_get_device_list");
    // SAFETY: the list came from the call above, and no device of it is used.
    unsafe { rdma.always().ibv_free_device_list(list) };
    Some(devices)
}

/// Starts the CUDA driver for the process: its answer.
fn gpu_started<W: World>(w: &W) -> Option<CUresult> {
    let gpu = resolved(Gpu::resolve(w), "libcuda.so.1")?;
    // SAFETY: `cuInit` takes 0.
    Some(unsafe { gpu.at(sites::GPU).cuInit(0) })
}

/// Asks DPDK how many lcores run: none, since the EAL is not started.
fn net_lcores<W: World>(w: &W) -> Option<u32> {
    let net = resolved(Net::resolve(w), "DPDK of ABI 26")?;
    // SAFETY: it reads the EAL's state, started or not.
    Some(unsafe { net.at(sites::NET).rte_lcore_count() })
}

/// Asks SPDK whether the program started the EAL itself: `true` while nothing has started it.
fn storage_external<W: World>(w: &W) -> Option<bool> {
    let storage = resolved(Storage::resolve(w), "SPDK 26.01")?;
    // SAFETY: it reads the env layer's state, started or not.
    Some(unsafe { storage.at(sites::STORAGE).spdk_env_dpdk_external_init() })
}

/// Asks libbpf what the loopback interface has attached: its answer, and the mode it read.
fn loopback_programs<W: World>(w: &W) -> Option<(c_int, u8)> {
    let programs = resolved(Programs::resolve(w), "libbpf.so.1")?;
    let mut opts = devlib_bpf::abi::bpf_xdp_query_opts::sized();
    // SAFETY: the options are live for the call, with `sz` their size; interface 1 is the
    // loopback of every network namespace.
    let answer = unsafe {
        programs
            .at(sites::PROGRAMS)
            .bpf_xdp_query(1, 0, &raw mut opts)
    };
    Some((answer, opts.attach_mode))
}

#[test]
fn one_world_is_told_the_calls_of_all_five_families() {
    let watch = Arc::new(Watch::default());
    let w = observed! { observer: watch.clone() };
    let mut sites = Vec::new();

    if let Some(devices) = rdma_devices(&w) {
        assert!(devices >= 0, "{devices}");
        assert_eq!(
            watch.of("ibverbs."),
            [
                ("ibverbs.ibv_free_device_list", Seen::ONCE),
                ("ibverbs.ibv_get_device_list", Seen::ONCE),
            ]
        );
        sites.push(("joint.rdma", "ibverbs.ibv_get_device_list"));
    }

    if let Some(answer) = gpu_started(&w) {
        // A machine with the driver and no card is told so by the same call.
        let started = if answer == CUresult::SUCCESS {
            Seen::ONCE
        } else {
            assert_eq!(answer, CUresult::NO_DEVICE);
            Seen {
                entered: 1,
                succeeded: 0,
                failed: 1,
            }
        };
        // Binding read the driver's version and asked its getter for the table's one entry:
        // world calls too.
        assert_eq!(
            watch.of("cuda."),
            [
                ("cuda.cuDriverGetVersion", Seen::ONCE),
                ("cuda.cuGetProcAddress_v2", Seen::ONCE),
                ("cuda.cuInit", started),
            ]
        );
        sites.push(("joint.gpu", "cuda.cuInit"));
    }

    if let Some(lcores) = net_lcores(&w) {
        assert_eq!(lcores, 0, "the EAL is not started");
        // Binding read DPDK's version.
        assert_eq!(
            watch.of("dpdk."),
            [
                ("dpdk.rte_lcore_count", Seen::ONCE),
                ("dpdk.rte_version", Seen::ONCE),
            ]
        );
        sites.push(("joint.net", "dpdk.rte_lcore_count"));
    }

    // SPDK's set names DPDK's EAL, bound just above: one object of it serves both. Its
    // version is pinned, so binding called nothing of SPDK.
    if let Some(external) = storage_external(&w) {
        assert!(external, "nothing has started the EAL");
        assert_eq!(
            watch.of("spdk."),
            [("spdk.spdk_env_dpdk_external_init", Seen::ONCE)]
        );
        sites.push(("joint.storage", "spdk.spdk_env_dpdk_external_init"));
    }

    if let Some((answer, mode)) = loopback_programs(&w) {
        assert_eq!(
            (answer, mode),
            (0, 0),
            "nothing is attached to the loopback"
        );
        // Binding read libbpf's release through its two functions: world calls too.
        assert_eq!(
            watch.of("bpf."),
            [
                ("bpf.bpf_xdp_query", Seen::ONCE),
                ("bpf.libbpf_major_version", Seen::ONCE),
                ("bpf.libbpf_minor_version", Seen::ONCE),
            ]
        );
        sites.push(("joint.programs", "bpf.bpf_xdp_query"));
    }

    let labelled = watch.sites.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(*labelled, sites);
}

/// A report that is first to open the three families: each version function it calls is told
/// to the world, as a table's first use would tell it.
#[test]
fn a_report_tells_the_world_each_version_call_it_makes() {
    let watch = Arc::new(Watch::default());
    let w = observed! { observer: watch.clone() };
    let report = devlib::report::<(
        devlib_ibverbs::Ibverbs,
        devlib_cuda::Cuda,
        devlib_dpdk::Dpdk,
        devlib_spdk::Spdk,
    )>(&w);
    let libraries: Vec<&str> = report.iter().map(devlib::Status::library).collect();
    assert_eq!(
        libraries,
        ["Cuda", "Ibverbs", "Dpdk", "Spdk"],
        "sorted by soname"
    );
    let found = |library: &str| {
        let status = report.iter().find(|s| s.library() == library);
        match status.map(devlib::Status::outcome) {
            Some(Ok(())) => true,
            Some(Err(LoadError::NotOffered { symbol: None, .. })) => {
                absent(library);
                false
            }
            other => panic!("{library} is installed and did not bind: {other:?}"),
        }
    };
    // libibverbs has no version function: its nodes are probed through the loader.
    let _ = found("Ibverbs");
    assert_eq!(watch.of("ibverbs."), []);
    let cuda = found("Cuda");
    if cuda {
        assert_eq!(watch.of("cuda."), [("cuda.cuDriverGetVersion", Seen::ONCE)]);
    }
    let dpdk = found("Dpdk");
    if dpdk {
        assert_eq!(watch.of("dpdk."), [("dpdk.rte_version", Seen::ONCE)]);
    }
    // SPDK's release is the one its declaration names: binding calls nothing of it. Its set
    // names DPDK's files, which the line before it had bound: one object of each serves both.
    if found("Spdk") {
        assert_eq!(watch.of("spdk."), []);
        assert_eq!(devlib_spdk::status(&w).to_string(), report[3].to_string());
    }
    // Each family's own status is the same line, and the binding is already the world's.
    assert_eq!(
        devlib_cuda::status(&w).to_string(),
        report[0].to_string(),
        "the CUDA driver's line"
    );
    assert_eq!(devlib_ibverbs::status(&w).outcome(), report[1].outcome());
    assert_eq!(devlib_dpdk::status(&w).outcome(), report[2].outcome());
    if cuda {
        assert_eq!(watch.of("cuda."), [("cuda.cuDriverGetVersion", Seen::ONCE)]);
    }
    if dpdk {
        assert_eq!(watch.of("dpdk."), [("dpdk.rte_version", Seen::ONCE)]);
    }
}
