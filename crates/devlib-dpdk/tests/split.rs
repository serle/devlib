//! A receive queue split over two pools by length, on a real port that offers it: each packet
//! arrives as a chain whose first segment holds its first bytes in a buffer of the header pool
//! and whose second holds the rest in one of the body pool.
//!
//! Behind `test_hw`: `tests/split.sh` runs this test behind one port of a cabled pair (its
//! namespace, with the capabilities DPDK's `mlx5` driver needs) and sends frames to it from the
//! other side. Without the port (`DEVLIB_SPLIT_PCI`) it says so and passes; a port that offers
//! no split is refused typed, which the test reports and asserts, and is then driven without one:
//! a port that offers a split of another kind is asked for this one through the raw calls, which
//! its driver must refuse too, and the sender's frames arrive whole in one pool.

#![cfg(feature = "test_hw")]

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::ffi::CStr;
use core::ptr::{null, null_mut};
use std::env;
use std::time::{Duration, Instant};

use common::{Bound, dpdk, no_standard_input};
use devlib::test_util::{Watch, absent};
use devlib_dpdk::abi::rte_mbuf;
use devlib_dpdk::{
    Eal, Mempool, MempoolSpec, Port, PortSpec, RxQueue, Split, SplitNotOffered, TxQueue, abi,
};
use worldports::World;
use worldports_host::observed;

worldports::sites! {
    split.receive: call(devlib_dpdk::rx_burst),
}

/// The bytes of each packet that go to the header pool.
const HEADER: u16 = 64;
/// The length of each frame the other side sends.
const FRAME: u32 = 606;
/// How long the test waits for the frames the other side sends.
const WAIT: Duration = Duration::from_secs(20);

/// A pool of `packets` buffers of `room` bytes.
fn pool<W: World>(d: &Bound<W>, eal: &Eal<W>, name: &'static CStr, room: u16) -> Mempool<W> {
    Mempool::new(
        d,
        eal,
        MempoolSpec {
            name,
            packets: 2047,
            cache: 0,
            private: 0,
            room,
            node: None,
        },
    )
    .expect("a pool")
}

/// The byte at `at` of a segment's data.
fn byte(segment: &rte_mbuf, at: u16) -> u8 {
    assert!(at < segment.data_len);
    let data = segment.buf_addr.cast::<u8>();
    // SAFETY: a segment's data is `data_len` bytes at `buf_addr + data_off`, and `at` is
    // within them.
    unsafe { *data.wrapping_add(usize::from(segment.data_off + at)) }
}

/// Asks the driver itself for a split at a length that devlib refused for it, through the raw
/// calls: one of them must fail.
#[expect(clippy::print_stdout, reason = "the run's answer is the test's report")]
fn driver_refuses<W: World>(d: &Bound<W>, id: u16, heads: &Mempool<W>, bodies: &Mempool<W>) {
    let mut info = abi::rte_eth_dev_info::default();
    // SAFETY: the port is probed, and `info` is valid for the write.
    assert_eq!(unsafe { d.rte_eth_dev_info_get(id, &raw mut info) }, 0);
    // SAFETY: the name is null or a C string of the driver's, alive while the EAL is.
    let driver = unsafe { CStr::from_ptr(info.driver_name) };
    let segment = |pool: &Mempool<W>, length| abi::rte_eth_rxseg {
        split: abi::rte_eth_rxseg_split {
            mp: pool.as_ptr(),
            length,
            offset: 0,
            proto_hdr: 0,
        },
    };
    let mut segments = [segment(heads, HEADER), segment(bodies, 0)];
    let mut rx = info.default_rxconf;
    rx.offloads = info.rx_queue_offload_capa & (1 << 20 | 1 << 13); // split, scatter
    rx.rx_seg = segments.as_mut_ptr();
    rx.rx_nseg = 2;
    let conf = abi::rte_eth_conf::default();
    // SAFETY: the port is this test's and not started.
    let configured = unsafe { d.rte_eth_dev_configure(id, 1, 1, &raw const conf) };
    assert_eq!(configured, 0, "configured");
    // SAFETY: the port is configured with this queue; the segments live through the call, the
    // pools past the port.
    let queue = unsafe { d.rte_eth_rx_queue_setup(id, 0, 256, 0, &raw const rx, null_mut()) };
    // SAFETY: as above; a null option asks for the driver's own.
    let sends = unsafe { d.rte_eth_tx_queue_setup(id, 0, 256, 0, null()) };
    assert_eq!(sends, 0, "a transmit queue");
    // SAFETY: the port is configured, and nothing else uses it.
    let started = (queue == 0).then(|| unsafe { d.rte_eth_dev_start(id) });
    println!("split: {driver:?} itself, at {HEADER} bytes: queue {queue}, start {started:?}");
    assert!(started != Some(0), "the driver took a split at a length");
}

/// Starts the port with no split and receives the sender's frames whole, in the second pool,
/// whose buffers hold them.
#[expect(clippy::print_stdout, reason = "the run's answer is the test's report")]
fn whole<W: World>(d: &Bound<W>, eal: Eal<W>, id: u16, pools: (Mempool<W>, Mempool<W>)) {
    let conf = abi::rte_eth_conf::default();
    let rx = [RxQueue {
        descriptors: 256,
        node: None,
        conf: None,
        pool: &pools.1,
        split: None,
    }];
    let tx = [TxQueue {
        descriptors: 256,
        node: None,
        conf: None,
    }];
    let spec = PortSpec {
        id,
        conf: &conf,
        rx: &rx,
        tx: &tx,
    };
    // SAFETY: the EAL is this world's; nothing else touches the port; no conf holds a pointer.
    let port = unsafe { Port::start(d, &eal, spec) }.expect("the port starts without a split");
    let began = Instant::now();
    let (mut ours, mut others, mut first) = (0_u32, 0_u32, None);
    let mut burst = [null_mut::<rte_mbuf>(); 32];
    while began.elapsed() < WAIT && ours < 64 {
        // SAFETY: the port is started with queue 0, which only this thread uses.
        let got = unsafe { d.at(sites::RECEIVE).rx_burst(id, 0, &mut burst) };
        for &mbuf in &burst[..usize::from(got)] {
            // SAFETY: a packet the queue answered is the caller's until freed.
            let packet = unsafe { &*mbuf };
            if packet.pkt_len != FRAME {
                others += 1;
                continue;
            }
            assert_eq!(packet.nb_segs, 1, "whole");
            assert_eq!(packet.pool, pools.1.as_ptr(), "in the queue's one pool");
            assert_eq!((byte(packet, 42), byte(packet, 64)), (0, 22), "its payload");
            first.get_or_insert_with(|| began.elapsed());
            ours += 1;
        }
        if got > 0 {
            // SAFETY: the packets are this thread's.
            unsafe { d.rte_pktmbuf_free_bulk(burst.as_mut_ptr(), u32::from(got)) };
        }
    }
    assert!(ours > 0, "no frame within {WAIT:?} ({others} others)");
    println!(
        "split: none: {ours} frames of {FRAME} bytes whole, the first after {first:?}, {others} others"
    );
    drop(port);
    drop(pools);
    eal.cleanup().expect("nothing holds the EAL");
}

#[test]
fn a_split_queue_puts_each_packets_head_and_rest_in_their_own_pools() {
    let Ok(pci) = env::var("DEVLIB_SPLIT_PCI") else {
        return absent("no port to split on (run tests/split.sh)");
    };
    let watch = Watch::family("dpdk");
    let w = observed! { observer: watch.clone() };
    let Some(d) = dpdk(&w) else { return };
    no_standard_input();
    let args = [
        "--in-memory",
        "--no-telemetry",
        "--lcores",
        "0",
        "-m",
        "1024",
        "-a",
        &pci,
        "--log-level",
        "*:error",
    ];
    // SAFETY: standard input is `/dev/null`, and no EAL is started in this process.
    let eal = unsafe { Eal::init(&d, &args) }.expect("the EAL starts");
    // A port whose driver DPDK does not drive here (ice wants vfio-pci; mlx5 is bifurcated)
    // is not probed: no port to split on.
    // SAFETY: the EAL is started.
    if unsafe { d.rte_eth_dev_count_avail() } == 0 {
        eal.cleanup().expect("nothing holds the EAL");
        return absent(&format!(
            "{pci} is not probed by DPDK (a driver that needs vfio-pci, not bound)"
        ));
    }
    // RTE_PKTMBUF_HEADROOM (128) is part of each room.
    let heads = pool(&d, &eal, c"devlib_split_head", 128 + 128);
    let bodies = pool(&d, &eal, c"devlib_split_body", 2048 + 128);
    let conf = abi::rte_eth_conf::default();
    let rx = [RxQueue {
        descriptors: 256,
        node: None,
        conf: None,
        pool: &heads,
        split: Some(Split {
            header: HEADER,
            rest: &bodies,
        }),
    }];
    let tx = [TxQueue {
        descriptors: 256,
        node: None,
        conf: None,
    }];
    let id = 0;
    // SAFETY: the EAL is this world's; nothing else touches the port; no conf holds a pointer.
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
    };
    let port = match started {
        Ok(port) => port,
        Err(e) => {
            let why = SplitNotOffered::find_in(e.error())
                .unwrap_or_else(|| panic!("a typed refusal, not {e}: {}", e.error()));
            println!("split: {pci} refused: {why}");
            assert!(
                !why.offered
                    || why.segments < 2
                    || !why.multi_pools
                    || !why.by_length
                    || !why.split_per_queue
                    || !why.scatter
            );
            if why.offered && !why.by_length {
                driver_refuses(&d, id, &heads, &bodies);
            }
            return whole(&d, eal, id, (heads, bodies));
        }
    };
    let facts = port.facts(&d).expect("the port's facts");
    assert!(facts.buffer_split && facts.split_segments >= 2 && facts.split_multi_pools);
    assert_eq!(port.pools().len(), 2, "the port holds both pools");

    let (mut packets, mut chained, mut short) = (0_u32, 0_u32, 0_u32);
    let mut lengths = (u32::MAX, 0_u32);
    let mut burst = [null_mut::<rte_mbuf>(); 32];
    let until = Instant::now() + WAIT;
    while Instant::now() < until && packets < 64 {
        // SAFETY: the port is started with queue 0, which only this thread uses.
        let got = unsafe { d.at(sites::RECEIVE).rx_burst(id, 0, &mut burst) };
        for &mbuf in &burst[..usize::from(got)] {
            // SAFETY: a packet the queue answered is the caller's until freed.
            let head = unsafe { &*mbuf };
            packets += 1;
            lengths = (lengths.0.min(head.pkt_len), lengths.1.max(head.pkt_len));
            assert_eq!(head.pool, heads.as_ptr(), "the head is the header pool's");
            if head.pkt_len <= u32::from(HEADER) {
                short += 1;
                continue;
            }
            assert_eq!(head.nb_segs, 2, "a chain of two");
            assert_eq!(head.data_len, HEADER, "the head holds the first bytes");
            // SAFETY: a chain of two: the next segment is the packet's.
            let rest = unsafe { &*head.next };
            assert_eq!(rest.pool, bodies.as_ptr(), "the rest is the body pool's");
            assert_eq!(
                u32::from(head.data_len) + u32::from(rest.data_len),
                head.pkt_len
            );
            // The sender's frames carry the bytes 0, 1, 2, … from offset 42 (after the Ethernet,
            // IPv4 and UDP headers): the split falls between bytes 21 and 22 of them.
            let (last, first) = (byte(head, 63), byte(rest, 0));
            assert_eq!((last, first), (21, 22), "split after the 64th byte");
            chained += 1;
        }
        if got > 0 {
            // SAFETY: the packets are this thread's; a chain is freed whole.
            unsafe { d.rte_pktmbuf_free_bulk(burst.as_mut_ptr(), u32::from(got)) };
        }
    }
    assert!(
        chained > 0,
        "no long packet arrived within {WAIT:?} ({packets} packets)"
    );
    println!(
        "split: {pci}: facts {facts:?}; {packets} packets ({} to {} bytes), {chained} split \
         {HEADER} + rest over the two pools, {short} no longer than the header",
        lengths.0, lengths.1
    );
    drop(port);
    drop((heads, bodies));
    eal.cleanup().expect("nothing holds the EAL");
}
