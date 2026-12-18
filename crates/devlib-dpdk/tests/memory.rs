//! What is not a port's on the real library: dynamic fields of a packet's header, memory DPDK
//! did not allocate, the EAL's workers and a thread of the program's own, and an epoll wait.
//! Each failure reads its documented code from its documented place, `rte_errno` or `errno`.
//!
//! One software port (`net_null0`) for the device a mapping is made on: no card, no huge
//! pages, no privilege. One test, because the EAL starts once in a process. Where DPDK is
//! absent, it says so and passes.

#![expect(
    clippy::multiple_unsafe_ops_per_block,
    reason = "a run of calls shares one contract, said once above it"
)]

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::ffi::{c_int, c_void};
use core::ptr::null_mut;

use common::{Bound, dpdk, port, start_eal};
use devlib::test_util::Watch;
use devlib_dpdk::codes::{EBADF, EBUSY, EEXIST, EINVAL, ENOENT};
use devlib_dpdk::{Mempool, MempoolSpec, abi, errno, per_lcore__lcore_id};
use worldports::World;
use worldports_host::observed;

/// The reason the last failed call left in `rte_errno`.
fn why<W: World>(d: &Bound<W>) -> c_int {
    errno(d.world()).expect("the word is found")
}

/// Dynamic fields and flags: registered, found again, and refused where the header's own
/// fields lie.
fn dynamic_fields_are_registered_and_found<W: World>(d: &Bound<W>) {
    let field = abi::rte_mbuf_dynfield::new(c"devlib.test.field", 8, 8);
    // SAFETY: (each call below) the EAL is started and the pointers are valid.
    let offset = unsafe { d.rte_mbuf_dynfield_register(&raw const field) };
    assert!(
        (96..=120).contains(&offset),
        "the free bytes of a header are 96 to 127: {offset}"
    );
    let mut found = abi::rte_mbuf_dynfield::default();
    // SAFETY: as above.
    let again =
        unsafe { d.rte_mbuf_dynfield_lookup(c"devlib.test.field".as_ptr(), &raw mut found) };
    assert_eq!((again, found.size, found.align), (offset, 8, 8));
    // SAFETY: as above.
    let missing =
        unsafe { d.rte_mbuf_dynfield_lookup(c"devlib.test.none".as_ptr(), &raw mut found) };
    assert_eq!((missing, why(d)), (-1, ENOENT.get()));

    // Bytes 64 to 71 hold `next` in the layout this crate speaks, so DPDK does not lend them:
    // the check a program makes once to know the layout is the one it was built for.
    let layout = abi::rte_mbuf_dynfield::new(c"devlib.test.layout", 8, 8);
    // SAFETY: as above.
    let lent = unsafe { d.rte_mbuf_dynfield_register_offset(&raw const layout, 64) };
    assert_eq!((lent, why(d)), (-1, EBUSY.get()));

    let flag = abi::rte_mbuf_dynflag::new(c"devlib.test.flag");
    let mut found = abi::rte_mbuf_dynflag::default();
    // SAFETY: as above.
    let bit = unsafe { d.rte_mbuf_dynflag_register(&raw const flag) };
    assert!((0..64).contains(&bit), "{bit}");
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rte_mbuf_dynflag_lookup(c"devlib.test.flag".as_ptr(), &raw mut found) },
        bit
    );
    // SAFETY: as above.
    let missing =
        unsafe { d.rte_mbuf_dynflag_lookup(c"devlib.test.noflag".as_ptr(), &raw mut found) };
    assert_eq!((missing, why(d)), (-1, ENOENT.get()));

    let (mut first, mut second) = ((0, 0), (0, 0));
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rte_mbuf_dyn_rx_timestamp_register(&raw mut first.0, &raw mut first.1) },
        0
    );
    assert_eq!(
        // SAFETY: as above.
        unsafe { d.rte_mbuf_dyn_rx_timestamp_register(&raw mut second.0, &raw mut second.1) },
        0
    );
    assert_eq!(
        first, second,
        "a second registration gives the same answers"
    );
    assert!(first.0 >= 96 && first.1.is_power_of_two(), "{first:?}");
}

/// Memory DPDK did not allocate: registered, mapped for a device, a pool made over it, and
/// taken back.
fn memory_of_the_programs_own_is_registered<W: World>(d: &Bound<W>, device: *mut abi::rte_device) {
    const LEN: usize = 1 << 21;
    const PAGE: usize = 4096;
    // SAFETY: an anonymous mapping of the test's own.
    let memory = unsafe {
        libc::mmap(
            null_mut(),
            LEN,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    assert_ne!(memory, libc::MAP_FAILED);
    // SAFETY: (each call below) the range is mapped, page-aligned, and stays so until it is
    // unregistered; the device is the null port's.
    unsafe {
        assert_eq!(d.rte_extmem_register(memory, LEN, null_mut(), 0, PAGE), 0);
        assert_eq!(
            (
                d.rte_extmem_register(memory, LEN, null_mut(), 0, PAGE),
                why(d)
            ),
            (-1, EEXIST.get())
        );
        let crooked = memory.byte_add(1);
        assert_eq!(
            (
                d.rte_extmem_register(crooked, PAGE, null_mut(), 0, PAGE),
                why(d)
            ),
            (-1, EINVAL.get())
        );
        assert_eq!(
            (d.rte_extmem_attach(memory, LEN), why(d)),
            (-1, EEXIST.get()),
            "the primary has it already"
        );
        assert_eq!(
            d.rte_mem_virt2iova(memory),
            memory.addr() as u64,
            "the EAL gives devices virtual addresses"
        );
        assert_eq!(
            d.rte_dev_dma_map(device, memory, memory.addr() as u64, LEN),
            0
        );
        assert_eq!(
            d.rte_dev_dma_unmap(device, memory, memory.addr() as u64, LEN),
            0
        );
    }
    // The physical address is the kernel's to tell, and it tells an ordinary user nothing.
    // SAFETY: as above.
    let physical = unsafe { d.rte_mem_virt2phy(memory) };
    // SAFETY: no argument.
    if unsafe { libc::geteuid() } != 0 {
        assert_eq!(physical, u64::MAX);
    }

    let lcore = per_lcore__lcore_id::resolve(d.world()).expect("the word is found");
    let over = abi::rte_pktmbuf_extmem {
        buf_ptr: memory,
        buf_iova: memory.addr() as u64,
        buf_len: LEN,
        elt_size: 2176,
    };
    // SAFETY: the memory is registered and outlives the pool.
    let pool = unsafe {
        d.rte_pktmbuf_pool_create_extbuf(
            c"devlib_test_ext".as_ptr(),
            63,
            0,
            0,
            2176,
            -1,
            &raw const over,
            1,
        )
    };
    assert!(!pool.is_null(), "rte_errno {}", why(d));
    let mut one = [null_mut(); 1];
    // SAFETY: `lcore` is this thread's, and the pool is live.
    assert_eq!(unsafe { d.alloc_bulk(&lcore, pool, &mut one) }, 0);
    // SAFETY: the pool just handed the packet out.
    let (flags, data) = unsafe { ((*one[0]).ol_flags, (*one[0]).buf_addr) };
    assert_ne!(
        flags & abi::RTE_MBUF_F_EXTERNAL,
        0,
        "a pinned buffer keeps its flag through a reset"
    );
    assert!(
        (memory.addr()..memory.addr() + LEN).contains(&data.addr()),
        "its data is in the memory given"
    );
    // SAFETY: the packet is this test's own.
    unsafe { d.rte_pktmbuf_free_bulk(one.as_mut_ptr(), 1) };
    // In bulk, over packets a sender left dirty: `alloc_bulk` resets each from its own fields
    // where the header's bulk reset reads the pool's private area, and for a pinned buffer
    // the two must leave the same packet.
    let mut eight = [null_mut(); 8];
    // SAFETY: `lcore` is this thread's, and the pool is live.
    assert_eq!(unsafe { d.alloc_bulk(&lcore, pool, &mut eight) }, 0);
    for &m in &eight {
        // SAFETY: the pool just handed the packet out, to this thread alone.
        unsafe {
            (*m).ol_flags |= 0x1ff;
            (*m).data_off = 7;
            (*m).pkt_len = 60;
            (*m).data_len = 60;
            (*m).port = 3;
            (*m).vlan_tci = 9;
            (*m).packet_type = 0x11;
        }
    }
    // SAFETY: the packets are this test's own. A free leaves a packet's fields as they are.
    unsafe { d.rte_pktmbuf_free_bulk(eight.as_mut_ptr(), 8) };
    let mut again = [null_mut(); 8];
    // SAFETY: as above.
    assert_eq!(unsafe { d.alloc_bulk(&lcore, pool, &mut again) }, 0);
    for &m in &again {
        // SAFETY: the pool just handed the packet out.
        let m = unsafe { m.read() };
        assert_eq!(
            m.ol_flags,
            abi::RTE_MBUF_F_EXTERNAL,
            "the pinned flag, and no other, outlives a reset"
        );
        assert_eq!(
            (m.data_off, m.pkt_len, m.data_len, m.vlan_tci, m.packet_type),
            (abi::RTE_PKTMBUF_HEADROOM, 0, 0, 0, 0)
        );
        assert_eq!((m.port, m.nb_segs), (abi::RTE_MBUF_PORT_INVALID, 1));
        assert!(m.next.is_null());
        assert!(
            (memory.addr()..memory.addr() + LEN).contains(&m.buf_addr.addr()),
            "its buffer is still the memory given"
        );
    }
    // SAFETY: the packets are this test's own; then the pool is whole, and not used again.
    unsafe {
        d.rte_pktmbuf_free_bulk(again.as_mut_ptr(), 8);
        d.rte_mempool_free(pool);
    }
    // SAFETY: nothing of DPDK's uses the range any more.
    unsafe {
        assert_eq!(d.rte_extmem_unregister(memory, LEN), 0);
        assert_eq!(
            (d.rte_extmem_unregister(memory, LEN), why(d)),
            (-1, ENOENT.get())
        );
        assert_eq!(
            (d.rte_extmem_detach(memory, LEN), why(d)),
            (-1, ENOENT.get())
        );
        assert_eq!(libc::munmap(memory, LEN), 0);
    }
}

unsafe extern "C" fn answers_42(arg: *mut c_void) -> c_int {
    // SAFETY: the launcher's contract: the word outlives the wait.
    unsafe { arg.cast::<u32>().write(1) };
    42
}

/// A worker runs a function, a thread of the program's own gets an lcore number and gives it
/// back, and an epoll wait answers as the kernel does.
fn threads_and_waits<W: World>(d: &Bound<W>, pool: &Mempool<W>) {
    let mut ran = 0_u32;
    assert_eq!(
        // SAFETY: lcore 1 is an enabled worker, and `ran` outlives the wait below.
        unsafe { d.rte_eal_remote_launch(answers_42, (&raw mut ran).cast(), 1) },
        0
    );
    assert_eq!(
        // SAFETY: lcore 1 is a worker.
        unsafe { d.rte_eal_wait_lcore(1) },
        42,
        "the wait answers what the function returned"
    );
    assert_eq!(ran, 1);

    std::thread::scope(|s| {
        s.spawn(|| {
            let lcore = per_lcore__lcore_id::resolve(d.world()).expect("the word is found");
            assert_eq!(
                lcore.read(),
                abi::LCORE_ID_ANY,
                "a thread DPDK does not know"
            );
            let mut four = [null_mut(); 4];
            // SAFETY: (each call below) `lcore` is this thread's; the pool is live; the
            // packets are this thread's own.
            unsafe {
                assert_eq!(
                    d.alloc_bulk(&lcore, pool.as_ptr(), &mut four),
                    0,
                    "it allocates past the caches"
                );
                d.rte_pktmbuf_free_bulk(four.as_mut_ptr(), 4);
                assert_eq!(d.rte_thread_register(), 0);
                assert_eq!(
                    lcore.read(),
                    2,
                    "the next free lcore number, in the same word"
                );
                assert_eq!(
                    d.alloc_bulk(&lcore, pool.as_ptr(), &mut four),
                    0,
                    "now through a cache of its own"
                );
                d.rte_pktmbuf_free_bulk(four.as_mut_ptr(), 4);
                d.rte_thread_unregister();
            }
            assert_eq!(lcore.read(), abi::LCORE_ID_ANY);
        });
    });

    let mut events = [abi::rte_epoll_event::default(); 2];
    // SAFETY: no argument beyond flags.
    let epoll = unsafe { libc::epoll_create1(0) };
    assert!(epoll >= 0);
    assert_eq!(
        // SAFETY: (the two) `events` has room for two.
        unsafe { d.rte_epoll_wait(epoll, events.as_mut_ptr(), 2, 0) },
        0,
        "nothing is ready"
    );
    assert_eq!(
        // SAFETY: as above; the descriptor is no one's.
        unsafe { d.rte_epoll_wait(9999, events.as_mut_ptr(), 2, 0) },
        -1
    );
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(EBADF.get()),
        "in errno, the host's"
    );
    // SAFETY: the descriptor is this function's own.
    unsafe { libc::close(epoll) };
}

#[test]
fn fields_memory_and_threads_answer_as_documented_and_leave_nothing() {
    let watch = Watch::family("dpdk");
    let w = observed! { observer: watch.clone() };
    let Some(d) = dpdk(&w) else { return };
    let eal = start_eal(&d, &["net_null0"]).expect("the EAL starts");
    let null = port(&d, c"net_null0");
    let mut info = abi::rte_eth_dev_info::default();
    // SAFETY: the EAL is started, the port exists and `info` is valid for the write.
    assert_eq!(unsafe { d.rte_eth_dev_info_get(null, &raw mut info) }, 0);
    let spec = MempoolSpec {
        name: c"devlib_test_memory",
        packets: 1023,
        cache: 32,
        private: 0,
        room: 2176,
        node: None,
    };
    let pool = Mempool::new(&d, &eal, spec).expect("a pool of 1023 packets");

    dynamic_fields_are_registered_and_found(&d);
    memory_of_the_programs_own_is_registered(&d, info.device);
    threads_and_waits(&d, &pool);

    assert_eq!(pool.in_use(), 0);
    pool.free().expect("every packet is back");
    // SAFETY: the port was never started, and its number is not used again.
    assert_eq!(unsafe { d.rte_eth_dev_close(null) }, 0);
    eal.cleanup().expect("nothing holds the environment");

    // Nothing leaked: what was made was unmade as often.
    let seen = watch.all();
    let ok = |entry: &str| seen.get(entry).map_or(0, |s| s.succeeded);
    let made = ok("dpdk.rte_pktmbuf_pool_create") + ok("dpdk.rte_pktmbuf_pool_create_extbuf");
    assert_eq!((made, ok("dpdk.rte_mempool_free")), (2, 2));
    assert_eq!(
        (
            ok("dpdk.rte_extmem_register"),
            ok("dpdk.rte_extmem_unregister")
        ),
        (1, 1)
    );
    assert_eq!(
        (ok("dpdk.rte_dev_dma_map"), ok("dpdk.rte_dev_dma_unmap")),
        (1, 1)
    );
    assert_eq!(
        (
            ok("dpdk.rte_thread_register"),
            ok("dpdk.rte_thread_unregister")
        ),
        (1, 1)
    );
    assert_eq!(
        (
            ok("dpdk.rte_eal_remote_launch"),
            ok("dpdk.rte_eal_wait_lcore")
        ),
        (1, 1)
    );
    assert_eq!(
        (ok("dpdk.alloc_bulk"), ok("dpdk.rte_pktmbuf_free_bulk")),
        (5, 5)
    );
    // A real failure is told to the world with its code, read from where the entry says.
    let code = |entry: &str| seen.get(entry).and_then(|s| s.code);
    assert_eq!(
        code("dpdk.rte_mbuf_dynfield_register_offset"),
        Some(EBUSY.get())
    );
    assert_eq!(code("dpdk.rte_extmem_detach"), Some(ENOENT.get()));
    assert_eq!(code("dpdk.rte_epoll_wait"), Some(EBADF.get()));
    assert_eq!(
        code("dpdk.rte_mem_virt2phy").is_some(),
        ok("dpdk.rte_mem_virt2phy") == 0
    );
}
