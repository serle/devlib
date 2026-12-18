//! The port owner on the real library: a `Port` configured, set up and started from one spec,
//! counted on its pool and the EAL, refused for a second owner of its number, kept while a
//! count is held, and stopped and closed by its last count, explicitly or by a drop.
//!
//! Software ports only (`net_null0` to `net_null2`): no card, no huge pages, no privilege. One
//! test, because the EAL starts once in a process. Where DPDK is absent, it says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use common::{dpdk, port, start_eal};
use devlib::test_util::{Seen, Watch};
use devlib_dpdk::codes::{EALREADY, EBUSY, EINVAL, EIO, ENODEV, ENOTSUP};
use devlib_dpdk::{
    CloseError, Mempool, MempoolSpec, NotEnded, Port, PortSpec, RxQueue, Split, SplitNotOffered,
    TxQueue, abi,
};
use worldports_host::observed;

#[test]
fn a_port_is_counted_on_its_pool_and_closed_by_its_last_count() {
    let watch = Watch::family("dpdk");
    let w = observed! { observer: watch.clone() };
    let Some(d) = dpdk(&w) else { return };
    let eal = start_eal(&d, &["net_null0", "net_null1", "net_null2"]).expect("the EAL starts");
    let pool = Mempool::new(
        &d,
        &eal,
        MempoolSpec {
            name: c"port-owner",
            packets: 1023,
            cache: 0,
            private: 0,
            room: 2176,
            node: None,
        },
    )
    .expect("a pool");
    let (first, second, third) = (
        port(&d, c"net_null0"),
        port(&d, c"net_null1"),
        port(&d, c"net_null2"),
    );
    let conf = abi::rte_eth_conf::default();
    let rx = [RxQueue {
        descriptors: 64,
        node: None,
        conf: None,
        pool: &pool,
        split: None,
    }];
    let tx = [TxQueue {
        descriptors: 64,
        node: None,
        conf: None,
    }];
    let spec = |id| PortSpec {
        id,
        conf: &conf,
        rx: &rx,
        tx: &tx,
    };

    // A start the driver refuses comes back with its spec, and the port is closed: its queues
    // hold nothing of the pool, and the number names no port after.
    watch.refuse_next("dpdk.rte_eth_dev_start", "EIO");
    // SAFETY: (each start below) the EAL is this world's, nothing else touches the three
    // ports, and no conf holds a pointer.
    let refused = unsafe { Port::start(&d, &eal, spec(third)) }.expect_err("refused");
    assert_eq!(refused.error().raw_os_error(), Some(EIO.get()));
    assert_eq!(refused.into_spec().id, third);
    assert_eq!(watch.of("dpdk.rte_eth_dev_close").succeeded, 1, "closed");
    // SAFETY: as above.
    let gone = unsafe { Port::start(&d, &eal, spec(third)) }.expect_err("closed for good");
    assert_eq!(gone.error().raw_os_error(), Some(ENODEV.get()));

    // SAFETY: as above.
    let owner = unsafe { Port::start(&d, &eal, spec(first)) }.expect("started");
    assert_eq!(watch.of("dpdk.rte_eth_dev_start").succeeded, 1);
    assert_eq!((owner.id(), owner.pools().len()), (first, 1));
    assert_eq!(pool.counts(), 2, "the port holds a count of its pool");

    // What it says of itself: net_null splits no packet.
    let facts = owner.facts(&d).expect("the port's facts");
    assert!(!facts.buffer_split, "{facts:?}");
    assert_eq!(facts.split_segments, 0);
    assert!(facts.max_rx_queues >= 1, "{facts:?}");

    // A split queue on a port that offers none is refused, typed, before the configure.
    let split_rx = [RxQueue {
        descriptors: 64,
        node: None,
        conf: None,
        pool: &pool,
        split: Some(Split {
            header: 64,
            rest: &pool,
        }),
    }];
    let configured = watch.of("dpdk.rte_eth_dev_configure");
    // SAFETY: as above.
    let no_split = unsafe {
        Port::start(
            &d,
            &eal,
            PortSpec {
                id: second,
                conf: &conf,
                rx: &split_rx,
                tx: &tx,
            },
        )
    }
    .expect_err("net_null splits no packet");
    let why = SplitNotOffered::find_in(no_split.error()).expect("typed");
    assert_eq!((why.port, why.offered, why.header), (second, false, 64));
    assert_eq!(watch.of("dpdk.rte_eth_dev_configure"), configured);
    assert_eq!(pool.counts(), 2, "no count of the refused port's pools");

    // A second owner of the number is refused before any call.
    let configured = watch.of("dpdk.rte_eth_dev_configure");
    // SAFETY: as above.
    let busy = unsafe { Port::start(&d, &eal, spec(first)) }.expect_err("one owner a port");
    assert_eq!(busy.error().raw_os_error(), Some(EBUSY.get()));
    assert_eq!(watch.of("dpdk.rte_eth_dev_configure"), configured);
    // Nor has another world of the process a way to it: the library starts one environment,
    // and a port is started over one.
    let other = observed! { observer: Watch::family("dpdk") };
    let beside = dpdk(&other).expect("the same library");
    let twice = start_eal(&beside, &[]).expect_err("one environment a process");
    assert_eq!(twice.raw_os_error(), Some(EALREADY.get()));

    // A queue's stop answers whose word the free of its ring is (the unit test of `stopped`
    // has each answer); net_null has no per-queue stop.
    // SAFETY: (each stop) no burst runs on the port.
    let no_stop = unsafe { owner.stop_rx(&d, 0) }.expect_err("net_null stops no queue");
    assert_eq!(no_stop.raw_os_error(), Some(ENOTSUP.get()));
    // SAFETY: as above.
    let unknown = unsafe { owner.start_rx(&d, 7) }.expect_err("no queue 7");
    assert_eq!(unknown.raw_os_error(), Some(EINVAL.get()));
    // SAFETY: as above.
    let dropped = unsafe { Port::start(&d, &eal, spec(second)) }.expect("started");
    assert_eq!(pool.counts(), 3);

    // The pool and the EAL are not ended under the port.
    let pool = match pool.free() {
        Err(e) if matches!(e.error(), NotEnded::Shared) => e.into_owner(),
        other => panic!("the port holds a count: {other:?}"),
    };

    // A count held keeps the port started; the last one closes it.
    let burst = owner.clone();
    let owner = match owner.close() {
        Err(CloseError::Kept(e)) if matches!(e.error(), NotEnded::Shared) => e.into_owner(),
        other => panic!("a clone holds a count: {other:?}"),
    };
    assert_eq!(watch.of("dpdk.rte_eth_dev_stop"), Seen::default());
    drop(burst);
    owner.close().expect("the last count closes it");
    assert_eq!(watch.of("dpdk.rte_eth_dev_stop").succeeded, 1);
    assert_eq!(watch.of("dpdk.rte_eth_dev_close").succeeded, 2);
    assert_eq!(pool.counts(), 2);

    // A drop does the same through the calls no test can refuse.
    drop(dropped);
    assert_eq!(watch.of("dpdk.rte_eth_dev_close").succeeded, 3);
    assert_eq!(pool.counts(), 1);
    assert_eq!(pool.in_use(), 0, "net_null keeps no packet in its queue");

    pool.free().expect("every packet is back");
    eal.cleanup().expect("nothing holds the EAL");
}
