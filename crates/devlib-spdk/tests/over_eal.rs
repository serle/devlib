//! The env layer over the program's own EAL: devlib-dpdk's `Eal` started on huge pages, SPDK's
//! layer started over it holding a count, memory taken from it, and both ended in the order the
//! counts allow. Where DPDK, SPDK or free huge pages are absent, the test says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use std::fs;

use common::{no_standard_input, spdk};
use devlib::LoadError;
use devlib::errno::EALREADY;
use devlib::test_util::{Seen, Watch, absent};
use devlib_spdk::{Dma, DmaSpec, Env};
use worldports_host::observed;

/// The EAL's entries an `Eal` calls.
#[devlib::table(library = devlib_dpdk::Dpdk)]
struct Eals {
    rte_eal_init: _,
    rte_eal_cleanup: _,
    rte_eal_iova_mode: _,
    rte_lcore_count: _,
}

/// Whether the host has a free 1 GiB huge page: the env layer over an EAL needs huge pages.
fn free_huge_page() -> bool {
    fs::read_to_string("/sys/kernel/mm/hugepages/hugepages-1048576kB/free_hugepages")
        .ok()
        .and_then(|free| free.trim().parse::<u32>().ok())
        .is_some_and(|free| free > 0)
}

#[test]
fn the_env_layer_runs_over_the_programs_own_eal_and_ends_before_it() {
    let watch = Watch::family("spdk");
    let w = observed! { observer: watch.clone() };
    let Some(s) = spdk(&w) else { return };
    let d = match Eals::resolve(&w) {
        Ok(d) => d,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("DPDK's libraries of ABI 26 are not installed");
        }
        Err(other) => panic!("DPDK is installed and did not resolve: {other}"),
    };
    if !free_huge_page() {
        return absent("no free 1 GiB huge page: the env layer over an EAL needs one");
    }
    no_standard_input();
    let args = [
        "--in-memory",
        "--no-pci",
        "--no-telemetry",
        "--lcores",
        "0",
        "-m",
        "1024",
        "--log-level",
        "critical",
    ];
    // SAFETY: standard input is `/dev/null`, and SPDK's env layer has not started an EAL.
    let eal = unsafe { devlib_dpdk::Eal::init(&d, &args) }.expect("the EAL starts on huge pages");
    let env = Env::over(&s, &eal).expect("the env layer starts over it");
    assert!(env.is_over_eal());
    assert_eq!(eal.counts(), 2, "the env layer holds a count of the EAL");

    // A second start of either kind is refused before any call.
    let again = Env::over(&s, &eal).expect_err("one env layer a process");
    assert_eq!(again.error().raw_os_error(), Some(EALREADY.get()));
    assert_eq!(watch.of("spdk.spdk_env_dpdk_post_init"), Seen::ONCE);

    // SAFETY: the env layer is started; the buffer is no command's.
    let buffer = unsafe {
        Dma::new(
            &s,
            DmaSpec {
                len: 1 << 20,
                align: 4096,
                node: None,
            },
        )
    }
    .expect("memory from the EAL's huge pages");
    assert_eq!(buffer.len(), 1 << 20);
    drop(buffer);

    // The EAL is not cleaned up under the env layer; the layer ends first, then the EAL.
    let eal = match eal.cleanup() {
        Err(e) if matches!(e.error(), devlib_dpdk::NotEnded::Shared) => e.into_owner(),
        other => panic!("the env layer holds a count: {other:?}"),
    };
    env.fini().expect("nothing holds the env layer");
    assert_eq!(watch.of("spdk.spdk_env_dpdk_post_fini"), Seen::ONCE);
    eal.cleanup().expect("nothing holds the EAL");
    println!("over_eal: SPDK's env layer started over devlib-dpdk's EAL and ended before it");
}
