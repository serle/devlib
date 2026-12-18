//! SPDK and DPDK in one program, bound in either order: one object of each DPDK file serves
//! both families. SPDK lists `librte_eal.so.26` among the files its own need; DPDK declares it.
//! (devlib-spdk names devlib-dpdk for its `Eal` type only: binding either library binds
//! nothing of the other.)
//!
//! Each order runs in a process of its own. Nothing of either library is called: neither the
//! EAL nor SPDK's env layer is started. Where a library is absent the test says so and passes.

use std::collections::BTreeSet;
use std::fs;
use std::process::Command;

use devlib::test_util::absent;
use devlib::{LoadError, Origin};
use devlib_dpdk::Dpdk;
use devlib_spdk::Spdk;
use worldports_host::Host;

/// Which run of this binary is the one test, in a process of its own.
const ALONE: &str = "DEVLIB_SHARED_DPDK";

/// Runs `test` of this binary in a process of its own; `true` in that process.
fn alone(test: &str) -> bool {
    if std::env::var(ALONE).as_deref() == Ok(test) {
        return true;
    }
    let exe = std::env::current_exe().expect("the test binary's path");
    let out = Command::new(exe)
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(ALONE, test)
        .output()
        .expect("the test binary runs");
    let (stdout, stderr) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{test} failed in its own process ({}):\n{stdout}\n{stderr}",
        out.status
    );
    for line in stderr.lines().filter(|l| l.starts_with("skipped:")) {
        absent(line.trim_start_matches("skipped: "));
    }
    false
}

/// The files of this process whose name holds `part`, each once.
fn mapped(part: &str) -> BTreeSet<String> {
    let maps = fs::read_to_string("/proc/self/maps").expect("the process's own map");
    maps.lines()
        .filter_map(|line| line.split_whitespace().nth(5))
        .filter(|file| file.contains(part))
        .map(str::to_owned)
        .collect()
}

/// Whether the library bound; `false`, said once, where this machine lacks it.
fn bound<T>(opened: Result<T, LoadError>, library: &str) -> Option<T> {
    match opened {
        Ok(bound) => Some(bound),
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            absent(&format!("{library} is not installed"));
            None
        }
        Err(other) => panic!("{library} is installed and did not bind: {other}"),
    }
}

/// Every DPDK file in the process is there once: one object per soname, whoever asked first.
fn one_object_each() {
    for file in ["librte_eal.so", "librte_mempool.so", "librte_ring.so"] {
        let copies = mapped(file);
        assert_eq!(copies.len(), 1, "{file}: {copies:?}");
    }
}

#[test]
fn dpdk_bound_first_is_the_dpdk_spdk_then_uses() {
    if !alone("dpdk_bound_first_is_the_dpdk_spdk_then_uses") {
        return;
    }
    let Some(dpdk) = bound(Dpdk::open(&Host), "DPDK of ABI 26") else {
        return;
    };
    assert_eq!(dpdk.origin(), Origin::Opened);
    let eal = mapped("librte_eal.so");
    // SPDK's set then names files that are already there: the loader gives it those objects.
    let Some(spdk) = bound(Spdk::open(&Host), "SPDK 26.01") else {
        return;
    };
    assert_eq!(
        spdk.origin(),
        Origin::Opened,
        "SPDK's own files were not there"
    );
    assert_eq!(mapped("librte_eal.so"), eal, "the same file, and no second");
    one_object_each();
    // Each family's line is its own: SPDK prints none for the DPDK files it only needs.
    let report = devlib::report::<(Dpdk, Spdk)>(&Host);
    assert_eq!(report.len(), 2);
    assert!(report.iter().all(|status| status.outcome().is_ok()));
}

#[test]
fn spdk_bound_first_brings_the_dpdk_a_later_bind_of_dpdk_finds() {
    if !alone("spdk_bound_first_brings_the_dpdk_a_later_bind_of_dpdk_finds") {
        return;
    }
    let Some(spdk) = bound(Spdk::open(&Host), "SPDK 26.01") else {
        return;
    };
    assert_eq!(spdk.origin(), Origin::Opened);
    let eal = mapped("librte_eal.so");
    assert_eq!(eal.len(), 1, "SPDK's set brought the EAL in: {eal:?}");
    let Some(dpdk) = bound(Dpdk::open(&Host), "DPDK of ABI 26") else {
        return;
    };
    // The EAL is the file SPDK's set brought, devlib's own, and DPDK's other files are opened
    // beside it: one origin.
    assert_eq!(dpdk.origin(), Origin::Opened);
    assert_eq!(mapped("librte_eal.so"), eal, "the same file, and no second");
    one_object_each();
    let report = devlib::report::<(Dpdk, Spdk)>(&Host);
    assert!(report.iter().all(|status| status.outcome().is_ok()));
}
