//! The env layer starts once in a process on the real library, whichever world asks: a second
//! start is refused `EALREADY` and no call is made, from the world that started it, from another
//! host world and from `Host` itself, while the layer runs and after it ended. Nor does a start
//! of DPDK's own get past it.
//!
//! One test in a file of its own, because the start is the process's. Where SPDK is absent, it
//! says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use common::{Bound, spdk, start_env};
use devlib::errno::EALREADY;
use devlib::test_util::{Seen, Watch};
use devlib_spdk::{Env, abi};
use worldports::World;
use worldports_host::{Host, observed};

/// The EAL's entries an `Eal` calls.
#[devlib::table(library = devlib_dpdk::Dpdk)]
struct Eals {
    rte_eal_init: _,
    rte_eal_cleanup: _,
    rte_eal_iova_mode: _,
    rte_lcore_count: _,
}

/// Asks for a start in `s`'s world and asserts the refusal.
fn refused<W: World>(s: &Bound<W>, who: &str) {
    let mut opts = abi::spdk_env_opts::sized();
    // SAFETY: the structure is zeros with its size set.
    unsafe { s.spdk_env_opts_init(&raw mut opts) };
    // SAFETY: the options came from `spdk_env_opts_init`; standard input is `/dev/null` since
    // the first start; no other thread calls the library.
    let again = unsafe { Env::init(s, &opts) }.expect_err(who);
    assert_eq!(again.error().raw_os_error(), Some(EALREADY.get()), "{who}");
}

#[test]
fn a_second_start_is_refused_from_every_world_of_the_process() {
    let (watch, beside) = (Watch::family("spdk"), Watch::family("spdk"));
    let first = observed! { observer: watch.clone() };
    let second = observed! { observer: beside.clone() };
    let Some(s) = spdk(&first) else { return };
    let other = spdk(&second).expect("the same library");
    let host = spdk(&Host).expect("the same library");

    // Bound before the start, whose driver files would otherwise bring in part of DPDK's set.
    let d = Eals::resolve(&second).expect("DPDK is there where SPDK is");

    let env = start_env(&s, c"devlib-env-starts");
    refused(&s, "the world that started it");
    refused(&other, "another host world");
    refused(&host, "Host");

    env.fini().expect("nothing holds it");
    refused(&s, "the world that ended it");
    refused(&other, "another host world, after the end");
    refused(&host, "Host, after the end");
    assert_eq!(watch.of("spdk.spdk_env_init"), Seen::ONCE);
    assert_eq!(beside.of("spdk.spdk_env_init"), Seen::default(), "no call");

    // SPDK's start was DPDK's too, and DPDK refuses another, in any world.
    // SAFETY: standard input is `/dev/null`.
    let eal = unsafe { devlib_dpdk::Eal::init(&d, &["--in-memory", "--no-huge"]) }
        .expect_err("DPDK's start is the process's");
    assert_eq!(eal.error().raw_os_error(), Some(EALREADY.get()));
}
