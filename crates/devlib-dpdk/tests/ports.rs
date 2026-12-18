//! A port's life on the real library, from the EAL's start to its end, in a world whose
//! observer is told every call: each is counted, the answers of calls out of order and of what
//! a software port lacks are the documented ones, in the documented place, and afterwards
//! everything created was destroyed.
//!
//! Software ports only (`net_null0`, `net_ring0`): no card, no huge pages, no privilege. One
//! test, because the EAL starts once in a process. Where DPDK is absent, it says so and passes.

#![expect(
    clippy::multiple_unsafe_ops_per_block,
    reason = "a run of calls on one port shares one contract, said once above it"
)]

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::ffi::{CStr, c_int};
use core::ptr::null_mut;

use common::{Bound, bring_up, dpdk, port, start_eal};
use devlib::test_util::{Seen, Watch};
use devlib_dpdk::codes::{EALREADY, EBUSY, EEXIST, EINVAL, ENODEV, ENOMEM, ENOSYS, ENOTSUP};
use devlib_dpdk::{self as dp, Dpdk, Eal, Mempool, MempoolSpec, abi, errno, per_lcore__lcore_id};
use worldports::World;
use worldports_host::observed;

worldports::sites! {
    ports.configure: call(devlib_dpdk::rte_eth_dev_configure),
    ports.start: call(devlib_dpdk::rte_eth_dev_start),
}

const VDEVS: &[&str] = &["net_null0", "net_ring0"];

/// The reason the last failed call left in `rte_errno`.
fn why<W: World>(d: &Bound<W>) -> c_int {
    errno(d.world()).expect("the word is found")
}

fn the_environment_starts_once<W: World>(d: &Bound<W>, watch: &Watch) -> Eal<W> {
    // SAFETY: (the three) they read the EAL's state, started or not.
    let before = unsafe {
        (
            d.rte_eal_iova_mode(),
            d.rte_lcore_count(),
            d.rte_eal_process_type(),
        )
    };
    assert_eq!(
        before,
        (abi::rte_iova_mode::DC, 0, abi::rte_proc_type_t::PRIMARY)
    );

    watch.refuse_next("dpdk.rte_eal_init", "ENOMEM");
    let refused = start_eal(d, VDEVS).expect_err("refused");
    assert_eq!(
        (refused.raw_os_error(), why(d)),
        (Some(ENOMEM.get()), ENOMEM.get())
    );
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rte_lcore_count() },
        0,
        "a refused start started nothing"
    );

    let eal = start_eal(d, VDEVS).expect("the EAL starts");
    assert_eq!((eal.iova_mode(), eal.lcores()), (abi::rte_iova_mode::VA, 2));
    let twice = start_eal(d, VDEVS).expect_err("a second start");
    assert_eq!(
        (twice.raw_os_error(), why(d)),
        (Some(EALREADY.get()), EALREADY.get()),
        "a second start"
    );
    assert_eq!(
        watch.of("dpdk.rte_eal_init"),
        Seen {
            entered: 3,
            succeeded: 1,
            failed: 1,
            refused: 1,
            code: Some(EALREADY.get())
        },
        "the world was told the real failure with its code, read from rte_errno"
    );
    // SAFETY: as above.
    let after = unsafe {
        (
            d.rte_eal_iova_mode(),
            d.rte_lcore_count(),
            d.rte_eal_process_type(),
        )
    };
    assert_eq!(
        after,
        (abi::rte_iova_mode::VA, 2, abi::rte_proc_type_t::PRIMARY)
    );
    let lcore = per_lcore__lcore_id::resolve(d.world()).expect("the word is found");
    assert_eq!(
        lcore.read(),
        0,
        "the thread that started the EAL is its main lcore"
    );
    eal
}

/// What a port answers of itself.
fn a_port_answers_of_itself<W: World>(d: &Bound<W>, null: u16) {
    // SAFETY: (each call below) the EAL is started and every pointer is valid for its call.
    assert_eq!(unsafe { d.rte_eth_dev_count_avail() }, 2);
    let mut found = 77;
    // SAFETY: as above.
    let code = unsafe { d.rte_eth_dev_get_port_by_name(c"net_none".as_ptr(), &raw mut found) };
    assert_eq!(
        (code, found),
        (-ENODEV.get(), 77),
        "an unknown name leaves the number alone"
    );

    let mut info = abi::rte_eth_dev_info::default();
    // SAFETY: as above.
    assert_eq!(unsafe { d.rte_eth_dev_info_get(null, &raw mut info) }, 0);
    // SAFETY: the driver's name is a C string of the library's own.
    assert_eq!(unsafe { CStr::from_ptr(info.driver_name) }, c"net_null");
    assert!(info.max_rx_queues >= 1 && info.max_tx_queues >= 1 && !info.device.is_null());
    let mut untouched = abi::rte_eth_dev_info {
        max_mtu: 7,
        ..Default::default()
    };
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rte_eth_dev_info_get(99, &raw mut untouched) },
        -ENODEV.get()
    );
    assert_eq!(
        untouched.max_mtu, 7,
        "an invalid port is caught before the answer is touched"
    );

    assert_eq!(
        // SAFETY: as above.
        unsafe { (d.rte_eth_dev_socket_id(null), d.rte_eth_dev_socket_id(99)) },
        (0, -1)
    );
    let mut address = abi::rte_ether_addr::default();
    // SAFETY: as above.
    assert_eq!(unsafe { d.rte_eth_macaddr_get(null, &raw mut address) }, 0);
    assert_ne!(address.addr_bytes, [0; 6]);
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rte_eth_macaddr_get(99, &raw mut address) },
        -ENODEV.get()
    );
    let mut link = abi::rte_eth_link::default();
    // SAFETY: as above.
    assert_eq!(unsafe { d.rte_eth_link_get_nowait(null, &raw mut link) }, 0);
    assert_eq!(
        (link.link_speed(), link.link_duplex(), link.link_status()),
        (10_000, true, false)
    );
    let mut stats = abi::rte_eth_stats {
        ipackets: 7,
        ..Default::default()
    };
    // SAFETY: as above.
    assert_eq!(unsafe { d.rte_eth_stats_get(null, &raw mut stats) }, 0);
    assert_eq!(stats.ipackets, 0);
}

/// The codes of calls out of order, around one port brought up step by step.
fn calls_out_of_order_answer_their_codes<W: World>(d: &Bound<W>, null: u16, pool: &Mempool<W>) {
    let conf = abi::rte_eth_conf::default();
    assert_eq!(
        // SAFETY: (each call below) the port exists, no burst runs on it, and the pointers are
        // valid; the pool outlives the port.
        unsafe { d.rte_eth_dev_start(null) },
        -EINVAL.get(),
        "started before configured"
    );
    // SAFETY: as above.
    let code = unsafe { d.rte_eth_dev_configure(null, 60_000, 1, &raw const conf) };
    assert_eq!(code, -EINVAL.get(), "more queues than the port has");

    assert_eq!(
        // SAFETY: as above.
        unsafe {
            d.at(sites::CONFIGURE)
                .rte_eth_dev_configure(null, 1, 1, &raw const conf)
        },
        0
    );
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rte_eth_rx_queue_setup(null, 0, 64, 0, core::ptr::null(), pool.as_ptr()) },
        0
    );
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rte_eth_tx_queue_setup(null, 0, 64, 0, core::ptr::null()) },
        0
    );
    // SAFETY: as above.
    assert_eq!(unsafe { d.at(sites::START).rte_eth_dev_start(null) }, 0);

    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rte_eth_dev_configure(null, 1, 1, &raw const conf) },
        -EBUSY.get()
    );
    // SAFETY: as above.
    let code =
        unsafe { d.rte_eth_rx_queue_setup(null, 0, 64, 0, core::ptr::null(), pool.as_ptr()) };
    assert_eq!(code, -EBUSY.get(), "a queue of a started port");
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rte_eth_tx_queue_setup(null, 0, 64, 0, core::ptr::null()) },
        -EBUSY.get()
    );
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rte_eth_dev_start(null) },
        0,
        "starting twice is no failure"
    );
    let mut link = abi::rte_eth_link::default();
    // SAFETY: as above.
    assert_eq!(unsafe { d.rte_eth_link_get_nowait(null, &raw mut link) }, 0);
    assert!(link.link_status(), "a started null port's link is up");
}

/// What a software port has, and the `ENOTSUP` of what it lacks.
fn a_software_port_says_what_it_lacks<W: World>(d: &Bound<W>, null: u16, ring: u16) {
    let lacks = -ENOTSUP.get();
    let mut address = abi::rte_ether_addr {
        addr_bytes: [2, 0, 0, 0, 0, 1],
    };
    // SAFETY: (each call below) the ports are started, no burst runs, the pointers are valid.
    unsafe {
        assert_eq!(
            (
                d.rte_eth_dev_set_mtu(null, 1400),
                d.rte_eth_dev_set_mtu(ring, 1400)
            ),
            (0, lacks)
        );
        assert_eq!(
            (
                d.rte_eth_promiscuous_enable(null),
                d.rte_eth_promiscuous_disable(null)
            ),
            (0, lacks)
        );
        assert_eq!(
            (
                d.rte_eth_allmulticast_enable(null),
                d.rte_eth_allmulticast_disable(null)
            ),
            (0, lacks)
        );
        assert_eq!(
            d.rte_eth_dev_default_mac_addr_set(null, &raw mut address),
            0
        );
        assert_eq!(
            d.rte_eth_dev_default_mac_addr_set(ring, &raw mut address),
            lacks
        );
        assert_eq!(
            d.rte_eth_dev_set_mc_addr_list(null, &raw mut address, 1),
            lacks
        );
        // Neither driver stops or starts one queue alone.
        assert_eq!(
            (
                d.rte_eth_dev_rx_queue_stop(null, 0),
                d.rte_eth_dev_rx_queue_start(ring, 0)
            ),
            (lacks, lacks)
        );
    }
    let mut read = abi::rte_ether_addr::default();
    // SAFETY: as above.
    assert_eq!(unsafe { d.rte_eth_macaddr_get(null, &raw mut read) }, 0);
    assert_eq!(
        read.addr_bytes, address.addr_bytes,
        "the address set is the address read"
    );

    let mut rss = abi::rte_eth_rss_conf::default();
    let mut table = abi::rte_eth_rss_reta_entry64::default();
    // SAFETY: as above.
    unsafe {
        assert_eq!(d.rte_eth_dev_rss_hash_update(ring, &raw mut rss), lacks);
        assert_eq!(d.rte_eth_dev_rss_hash_conf_get(ring, &raw mut rss), lacks);
        assert_eq!(d.rte_eth_dev_rss_hash_conf_get(null, &raw mut rss), 0);
        // A table of a size the port does not have.
        assert_eq!(
            d.rte_eth_dev_rss_reta_update(null, &raw mut table, 64),
            -EINVAL.get()
        );
        assert_eq!(
            d.rte_eth_dev_rss_reta_query(null, &raw mut table, 64),
            -EINVAL.get()
        );
        assert_eq!(d.rte_eth_tx_done_cleanup(null, 0, 0), lacks);
        assert_eq!(d.rte_eth_dev_rx_intr_enable(null, 0), lacks);
        assert_eq!(d.rte_eth_dev_rx_intr_disable(null, 0), lacks);
        assert_eq!(
            d.rte_eth_dev_rx_intr_ctl_q(null, 0, -1, 1, null_mut()),
            lacks
        );
        assert_eq!(
            d.rte_eth_dev_rx_intr_ctl_q_get_fd(null, 0),
            -1,
            "no descriptor, and no reason"
        );
    }

    let clock = d
        .offered::<dp::rte_eth_read_clock>()
        .expect("DPDK 25.11 has it");
    let adjust = d
        .offered::<dp::rte_eth_timesync_adjust_freq>()
        .expect("DPDK 25.11 has it");
    let (mut ticks, mut time) = (
        7,
        abi::timespec {
            tv_sec: 7,
            tv_nsec: 7,
        },
    );
    // SAFETY: as above.
    unsafe {
        assert_eq!(clock.rte_eth_read_clock(null, &raw mut ticks), lacks);
        assert_eq!(d.rte_eth_timesync_enable(null), lacks);
        assert_eq!(d.rte_eth_timesync_disable(null), lacks);
        assert_eq!(d.rte_eth_timesync_read_time(null, &raw mut time), lacks);
        assert_eq!(d.rte_eth_timesync_write_time(null, &raw const time), lacks);
        assert_eq!(d.rte_eth_timesync_adjust_time(null, 1), lacks);
        assert_eq!(adjust.rte_eth_timesync_adjust_freq(null, 1), lacks);
        assert_eq!(
            d.rte_eth_timesync_read_rx_timestamp(null, &raw mut time, 0),
            lacks
        );
        assert_eq!(
            d.rte_eth_timesync_read_tx_timestamp(null, &raw mut time),
            lacks
        );
    }
    assert_eq!(
        (ticks, time.tv_sec, time.tv_nsec),
        (7, 7, 7),
        "a failure leaves them as they were"
    );
}

/// A software port has no flow rules: each call says so, in its own place, and fills the
/// error in.
fn flow_rules_fail_in_two_places<W: World>(d: &Bound<W>, null: u16) {
    let attr = abi::rte_flow_attr {
        bits: abi::rte_flow_attr::INGRESS,
        ..Default::default()
    };
    let pattern = [abi::rte_flow_item::default()];
    let actions = [abi::rte_flow_action::default()];
    assert_eq!(pattern[0].r#type, abi::rte_flow_item_type::END);
    let mut error = abi::rte_flow_error::default();
    // SAFETY: (each call below) the port is started; the pattern and the actions end with
    // their `END`; `error` is valid for the write.
    let code = unsafe {
        d.rte_flow_validate(
            null,
            &raw const attr,
            pattern.as_ptr(),
            actions.as_ptr(),
            &raw mut error,
        )
    };
    assert_eq!(
        (code, error.r#type),
        (-ENOSYS.get(), abi::rte_flow_error_type::UNSPECIFIED)
    );
    assert_eq!(
        // SAFETY: a real failure's message is a C string of the library's own.
        unsafe { CStr::from_ptr(error.message) },
        c"Function not implemented"
    );

    let mut error = abi::rte_flow_error::default();
    // SAFETY: as above.
    let flow = unsafe {
        d.rte_flow_create(
            null,
            &raw const attr,
            pattern.as_ptr(),
            actions.as_ptr(),
            &raw mut error,
        )
    };
    assert!(flow.is_null());
    assert_eq!(
        (why(d), error.r#type),
        (ENOSYS.get(), abi::rte_flow_error_type::UNSPECIFIED)
    );
    assert_eq!(
        // SAFETY: as above; no rule exists, and the port says so before it reads the null one.
        unsafe { d.rte_flow_destroy(null, null_mut(), &raw mut error) },
        -ENOSYS.get()
    );
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rte_flow_flush(null, &raw mut error) },
        -ENOSYS.get()
    );
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rte_flow_flush(99, &raw mut error) },
        -ENODEV.get()
    );
}

fn the_ports_close_and_the_environment_ends<W: World>(
    d: &Bound<W>,
    null: u16,
    ring: u16,
    pool: Mempool<W>,
    eal: Eal<W>,
) {
    let mut info = abi::rte_eth_dev_info::default();
    // SAFETY: (each call below) no burst runs on either port, and a closed port's number is
    // not used again but to see that it is refused.
    unsafe {
        assert_eq!(
            d.rte_eth_dev_close(ring),
            -EINVAL.get(),
            "a started port does not close"
        );
        assert_eq!(
            (d.rte_eth_dev_stop(ring), d.rte_eth_dev_stop(ring)),
            (0, 0),
            "stopping twice is no failure"
        );
        assert_eq!(d.rte_eth_dev_close(ring), 0);
        assert_eq!(
            d.rte_eth_dev_info_get(ring, &raw mut info),
            -ENODEV.get(),
            "the number is no port's now"
        );
        assert_eq!(d.rte_eth_dev_count_avail(), 1);
        assert_eq!(
            (d.rte_eth_dev_stop(null), d.rte_eth_dev_close(null)),
            (0, 0)
        );
        assert_eq!(d.rte_eth_dev_count_avail(), 0);
        assert_eq!(
            d.rte_mempool_avail_count(pool.as_ptr()),
            1023,
            "closing gave the queues' packets back"
        );
    }
    assert_eq!(pool.in_use(), 0);
    let eal = match eal.cleanup() {
        Err(e) if matches!(e.error(), dp::NotEnded::Shared) => e.into_owner(),
        other => panic!("the pool holds a count: {other:?}"),
    };
    pool.free().expect("every packet is back");
    eal.cleanup().expect("nothing holds the environment");
}

#[test]
fn a_port_lives_and_ends_told_call_by_call_and_leaves_nothing() {
    let watch = Watch::family("dpdk");
    let w = observed! { observer: watch.clone() };
    let Some(d) = dpdk(&w) else { return };
    let eal = the_environment_starts_once(&d, &watch);
    let (null, ring) = (port(&d, c"net_null0"), port(&d, c"net_ring0"));
    a_port_answers_of_itself(&d, null);

    watch.refuse_next("dpdk.rte_pktmbuf_pool_create", "ENOSPC");
    let spec = MempoolSpec {
        name: c"devlib_test_ports",
        packets: 1023,
        cache: 32,
        private: 0,
        room: 2176,
        node: None,
    };
    let refused = Mempool::new(&d, &eal, spec);
    assert!(
        matches!(&refused, Err(e) if e.error().raw_os_error() == Some(28)),
        "{refused:?}"
    );
    let pool = Mempool::new(&d, &eal, spec).expect("a pool of 1023 packets");
    assert_eq!(eal.counts(), 2, "the pool holds a count");
    let twice = Mempool::new(&d, &eal, spec);
    assert!(
        matches!(&twice, Err(e) if e.error().raw_os_error() == Some(EEXIST.get())),
        "{twice:?}"
    );

    calls_out_of_order_answer_their_codes(&d, null, &pool);
    bring_up(&d, ring, pool.as_ptr());
    a_software_port_says_what_it_lacks(&d, null, ring);
    flow_rules_fail_in_two_places(&d, null);
    the_ports_close_and_the_environment_ends(&d, null, ring, pool, eal);

    // Every function of a port and of a flow rule was called, but the ones only a burst
    // reaches; and each call the world was told of ended once.
    let seen = watch.all();
    let in_a_burst = ["_callback", "rte_eth_fp_ops"];
    let mut called = 0;
    for entry in Dpdk::ENTRIES {
        let told = seen
            .get(format!("dpdk.{entry}").as_str())
            .copied()
            .unwrap_or_default();
        let of_a_port = entry.starts_with("rte_eth_") || entry.starts_with("rte_flow_");
        if of_a_port && !in_a_burst.iter().any(|part| entry.contains(part)) {
            assert!(told.entered >= 1, "{entry} was called");
            called += 1;
        }
        let ended = told.succeeded + told.failed + told.refused;
        assert_eq!(told.entered, ended, "{entry}: each call ended once");
    }
    assert_eq!(called, 44, "the port's and the flow rules' entries");
    let sites = watch.sites();
    assert_eq!(
        *sites,
        [
            ("ports.configure", "dpdk.rte_eth_dev_configure"),
            ("ports.start", "dpdk.rte_eth_dev_start")
        ]
    );
    drop(sites);
    // What a call is made on is the one handle its row names: the port, for a queue's call
    // too, where the queue is an ordinary argument.
    let order = watch.order();
    let on = |entry: &str| {
        order
            .iter()
            .find(|(e, _)| *e == entry)
            .and_then(|(_, on)| *on)
    };
    assert_eq!(on("dpdk.rte_eth_dev_configure"), Some(u64::from(null)));
    assert_eq!(on("dpdk.rte_eth_rx_queue_setup"), Some(u64::from(null)));
    assert_eq!(on("dpdk.rte_eal_init"), None);
    drop(order);

    // Nothing leaked: what was made was unmade as often.
    let ok = |entry: &str| seen.get(entry).map_or(0, |s| s.succeeded);
    assert_eq!(
        (
            ok("dpdk.rte_pktmbuf_pool_create"),
            ok("dpdk.rte_mempool_free")
        ),
        (1, 1)
    );
    assert_eq!(ok("dpdk.rte_eth_dev_close"), 2, "both ports");
    assert_eq!(
        (ok("dpdk.rte_eal_init"), ok("dpdk.rte_eal_cleanup")),
        (1, 1)
    );
}
