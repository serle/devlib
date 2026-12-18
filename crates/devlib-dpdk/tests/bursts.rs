//! The three header functions and the two owners on the real library: the per-port table as a
//! port starts and stops, packets out and back in order through each path of an allocation,
//! callbacks inside a burst, refusals and a panic through the owners, and a pool that is whole
//! afterwards.
//!
//! Software ports only (`net_null0`, `net_ring0`): no card, no huge pages, no privilege. One
//! test, because the EAL starts once in a process. Where DPDK is absent, it says so and passes.

#![expect(
    clippy::multiple_unsafe_ops_per_block,
    reason = "a run of calls on one port shares one contract, said once above it"
)]

mod common;

use core::ffi::{c_uint, c_void};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU32, Ordering};
use std::panic::{AssertUnwindSafe, catch_unwind};

use common::{Bound, bring_up, dpdk, port, start_eal, take_down};
use devlib::ThreadLocal;
use devlib::test_util::Watch;
use devlib_dpdk::abi::rte_mbuf;
use devlib_dpdk::codes::{ENOBUFS, ENOMEM};
use devlib_dpdk::{
    self as dp, Eal, Mempool, MempoolSpec, Packets, abi, errno, per_lcore__lcore_id,
};
use worldports::World;
use worldports_host::observed;

worldports::sites! {
    bursts.send: call(devlib_dpdk::tx_burst),
    bursts.receive: call(devlib_dpdk::rx_burst),
}

const PACKETS: u32 = 2047;
const CACHE: u32 = 32;

/// How many packets the calling lcore's cache of `pool` holds.
fn cached<W: World>(pool: &Mempool<W>, lcore: &ThreadLocal<'_, c_uint>) -> u32 {
    // SAFETY: the pool is live and has a cache per lcore; this thread is an lcore, and its
    // cache is its own.
    unsafe { (*(*pool.as_ptr()).local_cache.add(lcore.read() as usize)).len }
}

/// The driver's receive function in `port`'s row of the table.
fn row<W: World>(d: &Bound<W>, port: u16) -> Option<abi::eth_rx_burst_t> {
    // SAFETY: a port's number is below the table's length, and no burst or start runs now.
    unsafe {
        (*d.global::<dp::rte_eth_fp_ops>()
            .element(usize::from(port))
            .as_ptr())
        .rx_pkt_burst
    }
}

/// Allocates `n` packets and checks each is reset, whatever its last user left in it.
fn allocate<W: World>(
    d: &Bound<W>,
    lcore: &ThreadLocal<'_, c_uint>,
    pool: &Mempool<W>,
    n: usize,
) -> Vec<*mut rte_mbuf> {
    let mut packets = vec![null_mut(); n];
    assert_eq!(
        // SAFETY: `lcore` is this thread's, and the pool is live.
        unsafe { d.alloc_bulk(lcore, pool.as_ptr(), &mut packets) },
        0,
        "{n} packets"
    );
    for &m in &packets {
        // SAFETY: the pool just handed `m` out.
        let m = unsafe { &*m };
        assert_eq!(
            (m.pkt_len, m.data_len, m.data_off, m.port),
            (0, 0, 128, u16::MAX)
        );
        assert_eq!(
            (
                m.ol_flags,
                m.packet_type,
                m.vlan_tci,
                m.vlan_tci_outer,
                m.tx_offload
            ),
            (0, 0, 0, 0, 0)
        );
        assert_eq!(
            (m.refcnt, m.nb_segs, m.next.is_null(), m.pool),
            (1, 1, true, pool.as_ptr())
        );
        assert_eq!((m.headroom(), m.tailroom()), (128, 2048));
    }
    packets
}

/// Writes in every field a reset must put back, as a port and a program would.
fn dirty(packets: &[*mut rte_mbuf]) {
    for &m in packets {
        // SAFETY: each packet is this test's own.
        let m = unsafe { &mut *m };
        (m.pkt_len, m.data_len, m.data_off, m.port) = (64, 64, 0, 3);
        (
            m.ol_flags,
            m.packet_type,
            m.vlan_tci,
            m.vlan_tci_outer,
            m.tx_offload,
        ) = (1, 9, 5, 6, 7);
    }
}

fn free<W: World>(d: &Bound<W>, packets: &mut [*mut rte_mbuf]) {
    let count = c_uint::try_from(packets.len()).expect("fewer than a pool");
    // SAFETY: each packet is this test's own, and none is used again.
    unsafe { d.rte_pktmbuf_free_bulk(packets.as_mut_ptr(), count) };
}

/// Sends `packets` on the ring port and receives them back: all of them, in order.
fn round_trip<W: World>(d: &Bound<W>, ring: u16, packets: &mut [*mut rte_mbuf]) {
    let sent_in = packets.to_vec();
    // SAFETY: (the two) the port is started, its queues are set up, and only this thread
    // uses them.
    let sent = unsafe { d.at(sites::SEND).tx_burst(ring, 0, packets) };
    assert_eq!(usize::from(sent), sent_in.len());
    let mut back = vec![null_mut(); sent_in.len() + 8];
    // SAFETY: as above.
    let received = unsafe { d.at(sites::RECEIVE).rx_burst(ring, 0, &mut back) };
    assert_eq!(
        &back[..usize::from(received)],
        &sent_in[..],
        "all of them, in order"
    );
}

/// The four paths of an allocation: from the cache, through a refill of it, past it, and with
/// no lcore; then a pool that runs out.
fn every_path_of_an_allocation<W: World>(d: &Bound<W>, ring: u16, pool: &Mempool<W>) {
    let lcore = per_lcore__lcore_id::resolve(d.world()).expect("the word is found");
    // A refill: more than the cache holds, by little enough to fill the cache as well.
    let had = cached(pool, &lcore);
    let mut refilled = allocate(d, &lcore, pool, had as usize + 4);
    assert_eq!(cached(pool, &lcore), CACHE, "the cache is left full");
    round_trip(d, ring, &mut refilled);
    // The cache alone: its hottest packets, from the top.
    let mut hot = allocate(d, &lcore, pool, 8);
    assert_eq!(cached(pool, &lcore), CACHE - 8);
    round_trip(d, ring, &mut hot);
    // Past the cache: what it has, then the pool's own dequeue for a rest too long to cache.
    let mut long = allocate(d, &lcore, pool, 600);
    assert_eq!(cached(pool, &lcore), 0);
    round_trip(d, ring, &mut long);
    // No lcore: a thread DPDK does not know has no cache.
    std::thread::scope(|s| {
        s.spawn(|| {
            let lcore = per_lcore__lcore_id::resolve(d.world()).expect("the word is found");
            assert_eq!(lcore.read(), abi::LCORE_ID_ANY);
            let mut uncached = allocate(d, &lcore, pool, 32);
            dirty(&uncached);
            free(d, &mut uncached);
        });
    });
    // Every packet comes back reset, whatever was left in it.
    for packets in [&mut refilled, &mut hot, &mut long] {
        dirty(packets);
        free(d, packets);
    }
    assert_eq!(pool.in_use(), 0);
    let mut again = allocate(d, &lcore, pool, 700);
    free(d, &mut again);

    // A pool that runs out: all or none, and a failed refill puts the cache back as it was.
    let mut most = allocate(d, &lcore, pool, PACKETS as usize - 10);
    assert_eq!(cached(pool, &lcore), 0);
    free(d, &mut most[..4]);
    assert_eq!(
        cached(pool, &lcore),
        4,
        "four packets in the cache, ten in the pool"
    );
    let last_four = most[..4].to_vec();
    let mut too_many = [null_mut(); 20];
    // SAFETY: `lcore` is this thread's, and the pool is live.
    let code = unsafe { d.alloc_bulk(&lcore, pool.as_ptr(), &mut too_many) };
    assert_eq!(
        code,
        -ENOBUFS.get(),
        "fourteen are left: the ring pool says ENOBUFS"
    );
    assert_eq!(
        cached(pool, &lcore),
        4,
        "nothing was taken: the four are still in the cache"
    );
    assert_eq!(pool.in_use(), PACKETS - 14);
    let four = allocate(d, &lcore, pool, 4);
    let mut expected = last_four;
    expected.reverse();
    assert_eq!(four, expected, "the same four, the last freed first");
    most[..4].copy_from_slice(&four);
    let mut rest = allocate(d, &lcore, pool, 10);
    let mut one = [null_mut(); 1];
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.alloc_bulk(&lcore, pool.as_ptr(), &mut one) },
        -ENOBUFS.get()
    );
    assert_eq!(pool.in_use(), PACKETS);
    free(d, &mut most);
    free(d, &mut rest);
    assert_eq!(pool.in_use(), 0, "the pool is whole");
}

/// `Packets` and `Mempool` over refusals, a short send and a panic.
fn the_owners_keep_every_packet<W: World>(
    d: &Bound<W>,
    watch: &Watch,
    ring: u16,
    pool: &Mempool<W>,
) {
    let lcore = per_lcore__lcore_id::resolve(d.world()).expect("the word is found");
    let mut orders = Packets::<_, 8>::new(d);
    watch.refuse_next("dpdk.alloc_bulk", "ENOBUFS");
    // SAFETY: (each call of the owners below) `lcore` is this thread's; the ring port is
    // started, its queues are set up, and only this thread uses them.
    assert_eq!(unsafe { orders.allocate(d, &lcore, pool) }, -ENOBUFS.get());
    assert!(
        orders.is_empty() && pool.in_use() == 0,
        "a refused allocation took nothing"
    );
    // SAFETY: as above.
    assert_eq!(unsafe { orders.allocate(d, &lcore, pool) }, 0);
    assert_eq!((orders.len(), pool.in_use()), (8, 8));
    let held = orders.as_slice().to_vec();

    watch.refuse_next("dpdk.tx_burst", "FAILED");
    assert_eq!(
        // SAFETY: as above.
        unsafe { orders.send(d, ring, 0) },
        0,
        "a refused send takes nothing"
    );
    assert_eq!(
        orders.as_slice(),
        &held[..],
        "and every packet is still owned, in order"
    );
    // SAFETY: as above.
    assert_eq!(unsafe { orders.send(d, ring, 0) }, 8);
    assert!(orders.is_empty());
    let mut quotes = Packets::<_, 32>::new(d);
    watch.refuse_next("dpdk.rx_burst", "FAILED");
    assert_eq!(
        // SAFETY: as above.
        unsafe { quotes.receive(d, ring, 0) },
        0,
        "a refused receive"
    );
    // SAFETY: as above.
    assert_eq!(unsafe { quotes.receive(d, ring, 0) }, 8);
    assert_eq!(quotes.as_slice(), &held[..]);
    assert_eq!(
        // SAFETY: as above.
        unsafe { quotes.receive(d, ring, 0) },
        0,
        "the queue is empty"
    );
    assert_eq!(quotes.len(), 8, "an empty burst adds nothing");
    quotes.clear();
    assert_eq!(
        (quotes.len(), pool.in_use()),
        (0, 0),
        "one call gave all of them back"
    );

    // A short send: the ring holds 1023, so a second 600 do not all fit.
    let (mut first, mut second) = (Packets::<_, 600>::new(d), Packets::<_, 600>::new(d));
    assert_eq!(
        // SAFETY: as above.
        unsafe {
            (
                first.allocate(d, &lcore, pool),
                second.allocate(d, &lcore, pool),
            )
        },
        (0, 0)
    );
    let (a, b) = (first.as_slice().to_vec(), second.as_slice().to_vec());
    // SAFETY: as above.
    assert_eq!(unsafe { first.send(d, ring, 0) }, 600);
    // SAFETY: as above.
    let fit = usize::from(unsafe { second.send(d, ring, 0) });
    assert!(fit > 0 && fit < 600, "{fit}");
    assert_eq!(
        second.as_slice(),
        &b[fit..],
        "the port took the first ones; the rest stay, in order"
    );
    let mut all = Packets::<_, 1200>::new(d);
    // SAFETY: as above.
    assert_eq!(usize::from(unsafe { all.receive(d, ring, 0) }), 600 + fit);
    assert_eq!(&all.as_slice()[..600], &a[..]);
    assert_eq!(&all.as_slice()[600..], &b[..fit]);
    // A program that passes packets on takes them out; nothing frees them then.
    let (mut raw, count) = second.into_raw();
    assert_eq!(count, 600 - fit);
    assert_eq!(pool.in_use(), 1200);
    free(d, &mut raw[..count]);
    drop(all);
    assert_eq!(pool.in_use(), 0);

    // A panic as the world is told of a send: the packets leak, and none is freed twice.
    let mut doomed = Packets::<_, 8>::new(d);
    // SAFETY: as above.
    assert_eq!(unsafe { doomed.allocate(d, &lcore, pool) }, 0);
    let mut leaked = doomed.as_slice().to_vec();
    watch.panic_next("dpdk.tx_burst");
    // SAFETY: as above.
    let panicked = catch_unwind(AssertUnwindSafe(|| unsafe { doomed.send(d, ring, 0) }));
    assert!(panicked.is_err());
    assert!(
        doomed.is_empty(),
        "they were out of the drop's reach before the call"
    );
    drop(doomed);
    assert_eq!(pool.in_use(), 8, "leaked, not freed");
    free(d, &mut leaked);
    assert_eq!(pool.in_use(), 0);
}

/// A pool with packets out is not freed: by `free`, which says how many, or by a drop.
fn a_pool_with_packets_out_is_leaked<W: World>(d: &Bound<W>, eal: &Eal<W>, watch: &Watch) {
    let lcore = per_lcore__lcore_id::resolve(d.world()).expect("the word is found");
    let spec = MempoolSpec {
        name: c"devlib_test_small",
        packets: 63,
        cache: 0,
        private: 0,
        room: 2176,
        node: None,
    };
    watch.refuse_next("dpdk.rte_pktmbuf_pool_create", "ENOMEM");
    let refused = Mempool::new(d, eal, spec).expect_err("refused");
    assert!(
        refused.error().raw_os_error() == Some(ENOMEM.get()),
        "{refused:?}"
    );
    assert_eq!(refused.into_spec().name, spec.name, "the spec comes back");
    assert_eq!(errno(d.world()).ok(), Some(ENOMEM.get()));
    let small = Mempool::new(d, eal, spec).expect("a pool of 63");
    let mut out = Packets::<_, 4>::new(d);
    // SAFETY: `lcore` is this thread's.
    assert_eq!(unsafe { out.allocate(d, &lcore, &small) }, 0);
    let still = small.free().expect_err("four packets are out");
    assert!(matches!(
        still.error(),
        dp::NotEnded::StillOut { packets: 4 }
    ));
    let small = still.into_owner();
    let raw = small.as_ptr();
    let freed = watch.of("dpdk.rte_mempool_free").entered;
    drop(small);
    assert_eq!(
        watch.of("dpdk.rte_mempool_free").entered,
        freed,
        "the drop freed nothing"
    );
    // The packets are still good memory: the pool was leaked, not unmapped under them.
    drop(out);
    // SAFETY: the pool is live, whole, and not used again.
    unsafe {
        assert_eq!(d.rte_mempool_in_use_count(raw), 0);
        d.always().rte_mempool_free(raw);
    }
}

unsafe extern "C" fn count_rx(
    _: u16,
    _: u16,
    _: *mut *mut rte_mbuf,
    nb: u16,
    _: u16,
    hits: *mut c_void,
) -> u16 {
    // SAFETY: the word is the test's counter, which outlives the callback.
    unsafe { &*hits.cast::<AtomicU32>() }.fetch_add(1, Ordering::Relaxed);
    nb
}

unsafe extern "C" fn hold_one_back(
    _: u16,
    _: u16,
    _: *mut *mut rte_mbuf,
    nb: u16,
    hits: *mut c_void,
) -> u16 {
    // SAFETY: as above.
    unsafe { &*hits.cast::<AtomicU32>() }.fetch_add(1, Ordering::Relaxed);
    nb.saturating_sub(1)
}

/// Callbacks run inside a burst, as a world call of their own: the receive ones after the
/// driver, on an empty burst too, and the transmit ones before it.
fn callbacks_run_inside_a_burst<W: World>(
    d: &Bound<W>,
    watch: &Watch,
    ring: u16,
    pool: &Mempool<W>,
) {
    let lcore = per_lcore__lcore_id::resolve(d.world()).expect("the word is found");
    let (received, sending) = (AtomicU32::new(0), AtomicU32::new(0));
    let word = |hits: &AtomicU32| core::ptr::from_ref(hits).cast_mut().cast::<c_void>();
    watch.refuse_next("dpdk.rte_eth_add_rx_callback", "ENOMEM");
    // SAFETY: (each call below) the port is started and only this thread uses its queues; the
    // counters outlive the callbacks, which are removed before this function returns.
    let refused = unsafe { d.rte_eth_add_rx_callback(ring, 0, count_rx, word(&received)) };
    assert!(refused.is_null());
    assert_eq!(errno(d.world()).ok(), Some(ENOMEM.get()));
    let nested = |entry: &str| watch.of(entry).entered;
    assert_eq!(
        nested("dpdk.rte_eth_call_rx_callbacks"),
        0,
        "no callback, no call of the callbacks"
    );

    // SAFETY: as above.
    let on_receive = unsafe { d.rte_eth_add_rx_callback(ring, 0, count_rx, word(&received)) };
    assert!(!on_receive.is_null());
    let mut none = [null_mut(); 8];
    watch.reset();
    // SAFETY: as above.
    assert_eq!(unsafe { d.rx_burst(ring, 0, &mut none) }, 0);
    assert_eq!(
        received.load(Ordering::Relaxed),
        1,
        "it ran on an empty burst"
    );
    let order = watch.order();
    assert_eq!(order.len(), 2, "{order:?}");
    assert_eq!(
        (order[0].0, order[1].0),
        ("dpdk.rx_burst", "dpdk.rte_eth_call_rx_callbacks")
    );
    assert!(order[0].1.is_some(), "a burst is made on its queue");
    assert_eq!(
        order[0].1, order[1].1,
        "and the callbacks' call on the same one"
    );

    // SAFETY: as above.
    let on_send = unsafe { d.rte_eth_add_tx_callback(ring, 0, hold_one_back, word(&sending)) };
    assert!(!on_send.is_null());
    let mut eight = allocate(d, &lcore, pool, 8);
    // SAFETY: as above.
    let sent = unsafe { d.tx_burst(ring, 0, &mut eight) };
    assert_eq!(
        (sent, sending.load(Ordering::Relaxed)),
        (7, 1),
        "the driver was given what the callback answered"
    );
    assert_eq!(nested("dpdk.rte_eth_call_tx_callbacks"), 1);
    let mut back = [null_mut(); 16];
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rx_burst(ring, 0, &mut back) },
        7,
        "seven reached the port"
    );
    assert_eq!(received.load(Ordering::Relaxed), 2);
    assert_eq!(&back[..7], &eight[..7]);

    // The driver has handed the packets over by the time the callbacks are called, so a refusal
    // of that call takes none back: they run, and the caller has every packet.
    // SAFETY: as above.
    assert_eq!(unsafe { d.tx_burst(ring, 0, &mut eight) }, 7);
    watch.refuse_next("dpdk.rte_eth_call_rx_callbacks", "FAILED");
    back = [null_mut(); 16];
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rx_burst(ring, 0, &mut back) },
        7,
        "a refused call of the callbacks loses no packet"
    );
    assert_eq!(&back[..7], &eight[..7]);
    assert_eq!(received.load(Ordering::Relaxed), 3);

    // SAFETY: as above; no burst runs on another thread.
    unsafe {
        assert_eq!(d.rte_eth_remove_rx_callback(ring, 0, on_receive), 0);
        assert_eq!(d.rte_eth_remove_tx_callback(ring, 0, on_send), 0);
        assert_eq!(d.rx_burst(ring, 0, &mut none), 0);
    }
    assert_eq!(
        received.load(Ordering::Relaxed),
        3,
        "a removed callback no longer runs"
    );
    assert_eq!(
        nested("dpdk.rte_eth_call_rx_callbacks"),
        3,
        "nor is the call of the callbacks made"
    );
    free(d, &mut eight);
}

unsafe extern "C" fn buffer_freed(_: *mut c_void, freed: *mut c_void) {
    // SAFETY: the word is the test's counter, which outlives the buffer.
    unsafe { &*freed.cast::<AtomicU32>() }.fetch_add(1, Ordering::Relaxed);
}

/// The null port: it makes packets up on receive and frees them on send, and a buffer attached
/// to a packet is given back by its callback inside that send, on this thread.
fn the_null_port_frees_what_it_is_sent<W: World>(d: &Bound<W>, null: u16, pool: &Mempool<W>) {
    let lcore = per_lcore__lcore_id::resolve(d.world()).expect("the word is found");
    let mut made = Packets::<_, 32>::new(d);
    // SAFETY: (each call below) the port is started and only this thread uses its queues.
    assert_eq!(unsafe { made.receive(d, null, 0) }, 32);
    assert_eq!(pool.in_use(), 32);
    // SAFETY: the port just handed the packet over.
    let first = unsafe { &*made.as_slice()[0] };
    assert_eq!((first.pkt_len, first.data_len, first.port), (64, 64, null));
    // SAFETY: the packet's own pointers, as the port filled them in.
    assert_eq!(unsafe { first.data() }.len(), 64);
    // SAFETY: as above.
    assert_eq!(unsafe { made.send(d, null, 0) }, 32);
    assert_eq!(
        (made.len(), pool.in_use()),
        (0, 0),
        "the port freed all it took"
    );
    let mut stats = abi::rte_eth_stats::default();
    // SAFETY: the port exists and `stats` is valid for the write.
    assert_eq!(unsafe { d.rte_eth_stats_get(null, &raw mut stats) }, 0);
    assert_eq!((stats.ipackets, stats.opackets), (32, 32));

    let freed = AtomicU32::new(0);
    let mut shared = abi::rte_mbuf_ext_shared_info {
        free_cb: Some(buffer_freed),
        fcb_opaque: core::ptr::from_ref(&freed).cast_mut().cast(),
        refcnt: 1,
    };
    let mut bytes = vec![0_u8; 2048];
    let mut one = allocate(d, &lcore, pool, 1);
    // SAFETY: the packet is fresh from the pool; the bytes and `shared` outlive the send
    // below, inside which the callback runs.
    unsafe {
        (*one[0]).attach_extbuf(
            bytes.as_mut_ptr().cast(),
            bytes.as_ptr().addr() as u64,
            2048,
            &raw mut shared,
        )
    };
    // SAFETY: the packet is this test's own.
    unsafe { ((*one[0]).data_len, (*one[0]).pkt_len) = (64, 64) };
    // SAFETY: as above.
    assert_eq!(unsafe { d.tx_burst(null, 0, &mut one) }, 1);
    assert_eq!(
        freed.load(Ordering::Relaxed),
        1,
        "the buffer came back inside the send"
    );
    assert_eq!(pool.in_use(), 0);
    let mut again = allocate(d, &lcore, pool, 1);
    free(d, &mut again);
}

#[test]
fn packets_go_out_and_back_and_the_pool_is_whole() {
    let watch = Watch::family("dpdk");
    let w = observed! { observer: watch.clone() };
    let Some(d) = dpdk(&w) else { return };
    let eal = start_eal(&d, &["net_null0", "net_ring0"]).expect("the EAL starts");
    let (null, ring) = (port(&d, c"net_null0"), port(&d, c"net_ring0"));
    let spec = MempoolSpec {
        name: c"devlib_test_bursts",
        packets: PACKETS,
        cache: CACHE,
        private: 0,
        room: 2176,
        node: None,
    };
    let pool = Mempool::new(&d, &eal, spec).expect("a pool");

    // The table's row: a function that answers 0 until the port starts, the driver's while
    // it runs, and the first again once it stops.
    let before = row(&d, ring);
    assert!(before.is_some());
    bring_up(&d, ring, pool.as_ptr());
    bring_up(&d, null, pool.as_ptr());
    let running = row(&d, ring);
    assert!(running.is_some() && running.map(|f| f as usize) != before.map(|f| f as usize));

    every_path_of_an_allocation(&d, ring, &pool);
    the_owners_keep_every_packet(&d, &watch, ring, &pool);
    a_pool_with_packets_out_is_leaked(&d, &eal, &watch);
    callbacks_run_inside_a_burst(&d, &watch, ring, &pool);
    the_null_port_frees_what_it_is_sent(&d, null, &pool);

    let sites = watch.sites();
    assert!(
        sites.contains(&("bursts.send", "dpdk.tx_burst"))
            && sites.contains(&("bursts.receive", "dpdk.rx_burst"))
    );
    drop(sites);
    // SAFETY: no burst runs.
    assert_eq!(unsafe { d.rte_eth_dev_stop(ring) }, 0);
    assert_eq!(
        row(&d, ring).map(|f| f as usize),
        before.map(|f| f as usize),
        "a stopped port's row answers 0 again"
    );
    take_down(&d, ring);
    take_down(&d, null);
    assert_eq!(pool.in_use(), 0, "nothing leaked");
    pool.free().expect("every packet is back");
    // The small pool leaked above keeps its count of the environment for good: a cleanup
    // would unmap its memory under whatever still reaches it.
    let kept = eal
        .cleanup()
        .expect_err("the leaked pool holds the environment");
    assert!(matches!(kept.error(), dp::NotEnded::Shared), "{kept:?}");
}
