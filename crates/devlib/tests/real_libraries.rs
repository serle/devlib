//! The real libraries on this host that the core's own tests ask through its test harness, each
//! skipped cleanly when absent: libcuda (its version, and `cuGetProcAddress` at each table's own
//! version), libibverbs (its `IBVERBS_*` nodes and rdma-core's release) and DPDK (two sonames,
//! opened or found in place, each by its own witness). Every other library's test on this host
//! is in its own crate.

use core::ffi::c_void;
use core::sync::atomic::AtomicBool;
use worldports::WorldCell;

use worldports_host::Host;

use core::ffi::c_char;
use devlib::__private::fixtures::harness;
use devlib::__private::table_version;
use std::ffi::CStr;

use devlib::Library;
use devlib::LoadError;
use devlib::Origin;
use devlib::Requirement;
use devlib::Version;
use devlib_cuda::Cuda;
use devlib_ibverbs::Ibverbs;

fn table<L: Library>(
    rows: &'static [Requirement],
    at: Option<Version>,
    entries: &[(&'static str, &[&'static str])],
) -> Result<Vec<*const c_void>, LoadError> {
    let flag: &'static WorldCell<AtomicBool> = Box::leak(Box::new(WorldCell::new()));
    harness::resolve::<L>(&Host, rows, at, entries, flag)
}

/// The names `dladdr` gives the entries.
fn names(entries: &[*const c_void]) -> Vec<String> {
    entries
        .iter()
        .map(|&e| harness::symbol_at(&Host, e).unwrap_or_else(|| "?".to_owned()))
        .collect()
}

/// Whether `open`'s result means the library is not on this host; says so if it does.
#[expect(
    clippy::print_stderr,
    reason = "a test says what it skipped, and what it found"
)]
fn absent<T>(name: &str, open: &Result<T, LoadError>) -> bool {
    match open {
        Err(e @ LoadError::NotOffered { symbol: None, .. }) => {
            eprintln!("skipped: {name} is not on this host ({e})");
            true
        }
        _ => false,
    }
}

const fn row(library: &'static str, capability: &'static str, required: Version) -> Requirement {
    Requirement {
        library,
        capability,
        consumer: "real",
        required,
    }
}

#[used]
#[unsafe(link_section = "devlib_rows")]
static CUDA_12020: [Requirement; 1] = [row("Cuda", "cuda:at-12020", Version::number(12020))];
#[used]
#[unsafe(link_section = "devlib_rows")]
static CUDA_13000: [Requirement; 1] = [row("Cuda", "cuda:at-13000", Version::number(13000))];

/// Entries of the real library, and what `cuGetProcAddress` returned for each at 12020
/// and at 13000 on driver 13000.
const GPA: [(&str, &str, &str); 6] = [
    ("cuCtxCreate", "cuCtxCreate_v3", "cuCtxCreate_v4"),
    (
        "cuStreamGetCaptureInfo",
        "cuStreamGetCaptureInfo_v2",
        "cuStreamGetCaptureInfo_v3",
    ),
    ("cuGraphAddNode", "cuGraphAddNode", "cuGraphAddNode_v2"),
    ("cuCtxGetDevice", "cuCtxGetDevice", "cuCtxGetDevice_v2"),
    (
        "cuMemPrefetchAsync",
        "cuMemPrefetchAsync_v2",
        "cuMemPrefetchAsync_v2",
    ),
    (
        "cuMemHostRegister",
        "cuMemHostRegister_v2",
        "cuMemHostRegister_v2",
    ),
];

#[test]
fn libcuda_resolves_each_table_at_its_own_version() {
    if !harness::isolated("libcuda_resolves_each_table_at_its_own_version", &[]) {
        return;
    }
    let open = Cuda::open_by(&Host, harness::soon(&Host));
    if absent("libcuda.so.1", &open) {
        return;
    }
    let cuda = match open {
        Err(e @ LoadError::DriverTooOld { .. }) => {
            eprintln!("skipped: this host's CUDA driver is below 13000, the rows here ({e})");
            return;
        }
        other => other.expect("libcuda.so.1 binds"),
    };
    assert_eq!(cuda.origin(), Origin::Opened);
    assert!(
        cuda.version() >= Version::number(13000),
        "{}",
        cuda.version()
    );
    let floor = cuda.floor().expect("rows are linked");
    assert_eq!(
        (floor.capability, floor.required),
        ("cuda:at-13000", Version::number(13000))
    );

    let decl = devlib::__private::declaration::<Cuda>();
    let at_12020 = table_version(decl, &[CUDA_12020[0].required]);
    let at_13000 = table_version(decl, &[CUDA_13000[0].required]);
    let entries: Vec<(&'static str, &[&'static str])> =
        GPA.iter().map(|g| (g.0, &[][..])).collect();
    let old = table::<Cuda>(&CUDA_12020, at_12020, &entries).expect("every entry at 12020");
    let new = table::<Cuda>(&CUDA_13000, at_13000, &entries).expect("every entry at 13000");
    assert_eq!(names(&old), GPA.map(|g| g.1), "at 12020, as gpa.out");
    assert_eq!(names(&new), GPA.map(|g| g.2), "at 13000, as gpa.out");

    // A bare lookup by name returns the oldest entry, the signature no table here declares.
    let bare = harness::symbol_in(&Host, c"libcuda.so.1", c"cuMemPrefetchAsync").expect("exported");
    let name = harness::symbol_at(&Host, bare);
    assert_eq!(name.as_deref(), Some("cuMemPrefetchAsync"));
    let (r, _) = (
        table::<Cuda>(&CUDA_12020, at_12020, &[("cuNoSuchEntry", &[])]),
        (),
    );
    assert_eq!(
        r.err(),
        Some(LoadError::NotOffered {
            library: "Cuda",
            symbol: Some("cuNoSuchEntry")
        })
    );
}

#[used]
#[unsafe(link_section = "devlib_rows")]
static VERBS: [Requirement; 2] = [
    row("Ibverbs", "rdma:dmabuf-mr", Version::node("IBVERBS_1.12")),
    row("Ibverbs", "rdma:dmabuf-gpu", Version::release("44")),
];
static VERBS_UNSEEN: [Requirement; 1] = [row("Ibverbs", "rdma:future", Version::release("999"))];

#[test]
fn libibverbs_binds_by_node_and_reads_rdma_cores_release() {
    if !harness::isolated("libibverbs_binds_by_node_and_reads_rdma_cores_release", &[]) {
        return;
    }
    let open = Ibverbs::open_by(&Host, harness::soon(&Host));
    if absent("libibverbs.so.1", &open) {
        return;
    }
    let verbs = open.expect("libibverbs.so.1 binds: IBVERBS_1.12 and rdma-core 44 or later");
    assert_eq!(verbs.origin(), Origin::Opened);
    assert_eq!(
        verbs.version(),
        Version::node("IBVERBS_1.13"),
        "the newest node devlib lists"
    );
    assert_eq!(verbs.floor().map(|r| r.capability), Some("rdma:dmabuf-mr"));
    let e = table::<Ibverbs>(
        &VERBS,
        None,
        &[
            ("ibv_reg_mr", &["IBVERBS_1.1"]),
            ("ibv_reg_mr_iova2", &["IBVERBS_1.8"]),
            ("ibv_import_pd", &["IBVERBS_1.10"]),
            ("ibv_reg_dmabuf_mr", &["IBVERBS_1.12"]),
        ],
    )
    .expect("every entry at its node");
    assert_eq!(
        names(&e),
        [
            "ibv_reg_mr",
            "ibv_reg_mr_iova2",
            "ibv_import_pd",
            "ibv_reg_dmabuf_mr"
        ]
    );
    // The release reading, through a row the fold never saw: refused, naming what was found.
    let Err(LoadError::DriverTooOld { found, .. }) =
        table::<Ibverbs>(&VERBS_UNSEEN, None, &[("ibv_reg_mr", &["IBVERBS_1.1"])])
    else {
        panic!("rdma-core 999 is not out yet");
    };
    assert!(found >= Version::release("44"), "rdma-core {found}");
    eprintln!("libibverbs: {}, rdma-core {found}", verbs.version());
}

/// A DPDK consumer's table: one call from each soname.
#[devlib::table(library = devlib_dpdk::Dpdk, requires("dpdk:test" = Version::release("24.11")))]
struct Eth {
    rte_version: unsafe extern "C" fn() -> *const c_char,
    rte_eth_dev_count_avail: unsafe extern "C" fn() -> u16,
}

/// Checks a bound DPDK through its table: the version string the version function gave, and
/// the ethdev call answering with no port (no EAL initialised).
#[expect(
    clippy::print_stderr,
    reason = "a test says what it skipped, and what it found"
)]
fn dpdk_resolves(origin: Origin) {
    let open = devlib_dpdk::Dpdk::open_by(&Host, harness::soon(&Host));
    if absent("librte_eal.so.26", &open) {
        return;
    }
    let dpdk = open.expect("DPDK 25.11 or later binds");
    assert_eq!(dpdk.origin(), origin);
    assert!(
        dpdk.version() >= Version::release("25.11.0"),
        "{}",
        dpdk.version()
    );
    assert_eq!(dpdk.floor().map(|r| r.capability), Some("dpdk:abi"));
    let eth = Eth::resolve_by(&Host, harness::soon(&Host)).expect("one entry from each soname");
    // SAFETY: rte_version takes nothing; callable before EAL init.
    let text = unsafe { (eth.rte_version)() };
    // SAFETY: a NUL-terminated static string.
    let text = unsafe { CStr::from_ptr(text) };
    assert_eq!(
        text.to_str().ok().and_then(|t| t.strip_prefix("DPDK ")),
        Some(dpdk.version().to_string().as_str())
    );
    // SAFETY: it reads the port array, empty before EAL init.
    assert_eq!(unsafe { (eth.rte_eth_dev_count_avail)() }, 0);
    eprintln!("dpdk: {} ({origin:?})", dpdk.version());
}

#[test]
fn dpdk_binds_both_sonames_opened() {
    if !harness::isolated("dpdk_binds_both_sonames_opened", &[]) {
        return;
    }
    dpdk_resolves(Origin::Opened);
}

#[test]
fn dpdk_held_by_the_process_is_found_by_each_sonames_witness() {
    if !harness::isolated(
        "dpdk_held_by_the_process_is_found_by_each_sonames_witness",
        &[],
    ) {
        return;
    }
    // A third party's global load of ethdev brings eal with it: both in the global scope, so
    // each soname's own witness finds its own object, not the first's.
    if !harness::load(&Host, c"librte_ethdev.so.26", true) {
        eprintln!("skipped: librte_ethdev.so.26 is not on this host");
        return;
    }
    dpdk_resolves(Origin::InProcess);
}

/// devlib's own rows are in every union, each under its own name.
#[test]
fn devlibs_own_rows_carry_their_names() {
    fn own<L: Library>() -> Vec<(&'static str, String)> {
        devlib::__private::union::<L>()
            .iter()
            // this test crate is the package `devlib` too: its tables' rows are named `*test*`
            .filter(|r| r.consumer == "devlib" && !r.capability.contains("test"))
            .map(|r| (r.capability, r.required.to_string()))
            .collect()
    }
    let row = |c: &'static str, v: &str| vec![(c, v.to_owned())];
    assert_eq!(own::<devlib_dpdk::Dpdk>(), row("dpdk:abi", "25.11.0"));
}
