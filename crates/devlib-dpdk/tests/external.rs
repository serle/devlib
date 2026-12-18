//! Memory of the program's own as owners on the real library: a registration counted on the
//! EAL, a pool whose buffers are cut from it, and a device's mapping of it, each holding a
//! count of the registration, so it is unregistered only when the last of them goes.
//!
//! One software port (`net_null0`): no card, no huge pages, no privilege. One test, because the
//! EAL starts once in a process. Where DPDK is absent, it says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use common::{dpdk, port, start_eal};
use devlib::test_util::Watch;
use devlib_dpdk::codes::EINVAL;
use devlib_dpdk::{
    External, ExternalPoolSpec, Mempool, MempoolSpec, Port, PortSpec, RxQueue, TxQueue, abi,
};
use worldports::{MapFlags, Os, Prot, World};
use worldports_host::observed;

const LEN: usize = 1 << 21;

#[test]
fn a_registration_outlives_every_pool_and_mapping_over_it() {
    let watch = Watch::family("dpdk");
    let w = observed! { observer: watch.clone() };
    let Some(d) = dpdk(&w) else { return };
    let eal = start_eal(&d, &["net_null0"]).expect("the EAL starts");
    assert_eq!(
        eal.iova_mode(),
        abi::rte_iova_mode::VA,
        "no device asks for PA here"
    );
    let mapping = w
        .os()
        .mmap_anon(LEN, Prot::READ_WRITE, MapFlags::PRIVATE)
        .expect("2 MiB of the test's own");
    let external = External::register(&d, &eal, mapping, 4096).expect("registered");
    assert_eq!((external.len(), external.counts()), (LEN, 1));
    assert_eq!(external.iova(), external.as_ptr().addr() as u64);

    // A pool over it: buffers that do not fit are refused before any call.
    let spec = ExternalPoolSpec {
        name: c"devlib_ext_owner",
        packets: 63,
        cache: 0,
        private: 0,
        room: 2176,
        node: None,
    };
    let made = watch.of("dpdk.rte_pktmbuf_pool_create_extbuf").entered;
    let too_many = Mempool::over(
        &d,
        &external,
        ExternalPoolSpec {
            packets: 4096,
            ..spec
        },
    )
    .expect_err("4096 buffers of 2176 bytes do not fit in 2 MiB");
    assert_eq!(too_many.error().raw_os_error(), Some(EINVAL.get()));
    assert_eq!(
        watch.of("dpdk.rte_pktmbuf_pool_create_extbuf").entered,
        made
    );
    let pool = Mempool::over(&d, &external, spec).expect("a pool over the range");
    assert_eq!(external.counts(), 2, "the pool holds a count");
    // The pool's own chunks hold the packets' headers: the buffers are the range's.
    let chunks = pool.chunks(&d).expect("this process made the pool");
    assert!(!chunks.is_empty());
    for chunk in &chunks {
        assert_eq!(chunk.iova, chunk.addr.as_ptr().addr() as u64, "VA mode");
        let inside = (external.as_ptr().addr()..external.as_ptr().addr() + LEN)
            .contains(&chunk.addr.as_ptr().addr());
        assert!(!inside, "headers are DPDK's memory, not the range");
    }

    // A started port, and its device's mapping of the range.
    let own = Mempool::new(
        &d,
        &eal,
        MempoolSpec {
            name: c"devlib_ext_port",
            packets: 1023,
            cache: 0,
            private: 0,
            room: 2176,
            node: None,
        },
    )
    .expect("the port's pool");
    let conf = abi::rte_eth_conf::default();
    let rx = [RxQueue {
        descriptors: 64,
        node: None,
        conf: None,
        pool: &own,
        split: None,
    }];
    let tx = [TxQueue {
        descriptors: 64,
        node: None,
        conf: None,
    }];
    let id = port(&d, c"net_null0");
    // SAFETY: the EAL is this world's, nothing else touches the port, and no conf holds a
    // pointer.
    let started = unsafe {
        Port::start(
            &d,
            &eal,
            PortSpec {
                id,
                conf: &conf,
                rx: &rx,
                tx: &tx,
            },
        )
    }
    .expect("started");
    let mapped = external
        .dma_map(&d, &started)
        .expect("mapped for the device");
    assert_eq!(external.counts(), 3, "the mapping holds a count");
    assert_eq!(started.counts(), 2, "and one of the port");

    // The handle goes first: nothing is undone while the pool and the mapping hold counts.
    let held = external.clone();
    drop(external);
    drop(started);
    pool.free().expect("every packet is back");
    let unregistered = || watch.of("dpdk.rte_extmem_unregister").succeeded;
    assert_eq!(unregistered(), 0, "the mapping still holds it");
    assert_eq!(held.counts(), 2);
    drop(mapped);
    assert_eq!(watch.of("dpdk.rte_dev_dma_unmap").succeeded, 1);
    assert_eq!(
        watch.of("dpdk.rte_eth_dev_close").succeeded,
        1,
        "the port went with it"
    );
    assert_eq!(unregistered(), 0);
    drop(held);
    assert_eq!(unregistered(), 1, "the last count unregisters it");
    drop(own);
    eal.cleanup().expect("nothing holds the environment");
    println!(
        "external: {} chunk(s) of headers in the pool over the range",
        chunks.len()
    );
    println!("external: a registration, a pool over it and a device mapping, undone in order");
}
