//! One EAL, one VFIO container, one map of a range shared by DPDK and SPDK. The kernel keeps
//! one IOVA map per range: the second library's map is answered `EEXIST`, and either library's
//! unmap takes the range from both, after which a device's write into it is dropped by the
//! IOMMU while its completion says success. devlib keeps one record per range in the `Eal`,
//! which devlib-dpdk's `DmaMap` and devlib-spdk's `Registration` both take a share of, so a
//! library's unmap waits for the range's last reach.
//!
//! This test shows the record holding on real devices, in both orders: a range DPDK maps for a
//! port and SPDK registers for a drive is one map, shared by two; a range overlapping it is
//! refused typed, before SPDK is called; SPDK's unregister is refused `EBUSY` while DPDK maps
//! the range, and while DPDK's dropped mapping is parked with the record; and after either
//! reach goes, the drive's read into the range still lands.
//!
//! DPDK's unmap must run first: it deletes its own record of a user map (one of 256 slots)
//! only when the kernel still holds the map. After each order, a raw `rte_dev_dma_unmap` of
//! the range answers `EINVAL` (DPDK has no record of it), not `EIO` (a stale record, the
//! kernel clearing nothing). Then 300 distinct ranges, more than DPDK's 256 slots, are
//! mapped by both and let go, alternating the orders, and a range is still mapped after.
//!
//! SPDK also maps and unmaps every registered range itself, when its first PCI device arrives and
//! its last leaves. So the last controller's detach under a shared range is refused, or waits when
//! the controller is dropped until the range's registration ends. And the first attach under a
//! shared range is refused before any call, whichever library had the range first; once the share
//! is over the same attach maps every range registered before it. A fabric's attach is not
//! refused.
//!
//! Behind `test_hw`: a real port and a real drive, both on `vfio-pci`, in one process. The drive
//! is only read, inside the range it is given. `tests/double_map.sh` binds both, runs this test
//! and gives both back:
//!
//! | Variable | What it holds |
//! |---|---|
//! | `DEVLIB_DM_PORT` | the port's PCI address, on `vfio-pci` |
//! | `NVME_DRIVE_RANGES` | the drive's range files, as `drive.rs` takes them: the first is read, and names the drive's PCI address |
//!
//! The EAL starts once per process, so this file is one test. Without the variables it says so
//! and passes.

#![cfg(feature = "test_hw")]

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;
#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
#[path = "../../devlib-dpdk/tests/common/mod.rs"]
mod dpdk_common;

use core::cell::Cell;
use core::ffi::{c_int, c_void};
use core::ptr::NonNull;
use std::ffi::CString;
use std::time::{Duration, Instant};

use common::{Bound, no_standard_input, spdk};
use devlib::test_util::{Watch, absent};
use devlib_dpdk::{External, Mempool, MempoolSpec, Port, PortSpec, RxQueue, TxQueue};
use devlib_spdk::{
    AttachError, Controller, ControllerSpec, Dma, DmaSpec, Env, RegisterError, Registration,
    RegistrationSpec, abi,
};
use worldports::{Leak, MapFlags, Mapped, Mapping, Os, Prot, World};
use worldports_host::observed;

const LEN: usize = 1 << 21;
const LIMIT: Duration = Duration::from_secs(10);
/// Distinct ranges mapped by both reaches and let go: more than DPDK's 256 user-map slots.
const CYCLES: usize = 300;

/// One read: how often its callback ran, and with what status.
#[derive(Default)]
struct Io {
    ran: Cell<u32>,
    status: Cell<abi::spdk_nvme_status>,
}

impl Io {
    fn arg(&self) -> *mut c_void {
        core::ptr::from_ref(self).cast_mut().cast()
    }

    /// How often it ended, and its status: code type and code.
    fn said(&self) -> (u32, u32, u32) {
        let status = self.status.get();
        (self.ran.get(), status.sct().0, u32::from(status.sc()))
    }
}

unsafe extern "C" fn done(ctx: *mut c_void, cpl: *const abi::spdk_nvme_cpl) {
    // SAFETY: `ctx` is the `Io` its command was submitted with, which outlives the command.
    let io = unsafe { &*ctx.cast::<Io>() };
    io.ran.set(io.ran.get() + 1);
    // SAFETY: the completion is valid during the call.
    io.status.set(unsafe { &*cpl }.status());
}

/// Reads 8 blocks at `lba` into `to`, polling until the read ends.
fn read<W: World>(
    s: &Bound<W>,
    q: *mut abi::spdk_nvme_qpair,
    ns: *mut abi::spdk_nvme_ns,
    to: *mut c_void,
    lba: u64,
) -> (c_int, Io) {
    let io = Io::default();
    // SAFETY: the pair and namespace are live and this thread's; `to` is 8 blocks the read may
    // write, and `io` outlives the command (it is polled to its end below).
    let rc = unsafe { s.spdk_nvme_ns_cmd_read(ns, q, to, lba, 8, done, io.arg(), 0) };
    let until = Instant::now() + LIMIT;
    while rc == 0 && io.ran.get() == 0 {
        // SAFETY: as above.
        let got = unsafe { s.spdk_nvme_qpair_process_completions(q, 0) };
        assert!(got >= 0, "the pair failed: {got}");
        assert!(Instant::now() < until, "no completion within {LIMIT:?}");
    }
    (rc, io)
}

#[expect(clippy::too_many_lines, reason = "one process, one start of the EAL")]
#[test]
fn a_range_reached_by_dpdk_and_spdk_is_one_shared_map_and_no_device_write_is_dropped() {
    let var = |name: &str| std::env::var(name).ok();
    let (Some(port_pci), Some(ranges)) = (var("DEVLIB_DM_PORT"), var("NVME_DRIVE_RANGES")) else {
        return absent("no port and drive on vfio-pci (run tests/double_map.sh)");
    };
    let first = ranges.split(':').next().expect("a range file");
    let range = common::range::Range::read(std::path::Path::new(first)).expect("the range file");
    let lba = range.span(0, 8).expect("8 blocks inside").lba();
    let drive_pci = range.pci.clone();
    let watch = Watch::family("spdk");
    let w = observed! { observer: watch.clone() };
    let Some(s) = spdk(&w) else { return };
    let Some(d) = dpdk_common::dpdk(&w) else {
        return;
    };
    no_standard_input();
    let args = [
        "--in-memory",
        "--no-telemetry",
        "--lcores",
        "0",
        "-m",
        "1024",
        "--iova-mode=va",
        "-a",
        &port_pci,
        "-a",
        &drive_pci,
        "--log-level",
        "critical",
    ];
    // SAFETY: standard input is `/dev/null`, and SPDK's env layer has not started an EAL.
    let eal = unsafe { devlib_dpdk::Eal::init(&d, &args) }.expect("the EAL starts");
    let env = Env::over(&s, &eal).expect("SPDK's env layer over the EAL");
    let trid = {
        let words = CString::new(format!("trtype:PCIe traddr:{drive_pci}")).expect("no NUL");
        let mut trid = abi::spdk_nvme_transport_id::default();
        // SAFETY: `trid` is valid for the write and the words are a C string.
        let parsed = unsafe { s.spdk_nvme_transport_id_parse(&raw mut trid, words.as_ptr()) };
        assert_eq!(parsed, 0);
        trid
    };
    let (ctrlr, q, ns) = attach(&s, &env, &trid);

    // The port: the first PCI port the EAL found, started with one queue each way.
    let id = 0;
    let pool = Mempool::new(
        &d,
        &eal,
        MempoolSpec {
            name: c"devlib_dm_port",
            packets: 1023,
            cache: 0,
            private: 0,
            room: 2176,
            node: None,
        },
    )
    .expect("the port's pool");
    let conf = devlib_dpdk::abi::rte_eth_conf::default();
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
    // SAFETY: the EAL is this world's, nothing else touches the port, and no conf holds a
    // pointer.
    let port = unsafe {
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
    .expect("the port starts");

    // The control: the drive reads into its own memory.
    let page = DmaSpec {
        len: 4096,
        align: 4096,
        node: None,
    };
    // SAFETY: the buffer is left alone while a command names it.
    let mut plain = unsafe { Dma::new(&s, page) }.expect("memory");
    let (rc, io) = read(&s, q, ns, plain.as_mut_ptr(), lba);
    assert_eq!(
        (rc, io.said()),
        (0, (1, 0, 0)),
        "the drive reads into the env layer's memory"
    );
    let want = plain.as_slice().to_vec();
    // Whether a read into `at` lands: the range is zeroed, read into, and compared.
    let lands = |(q, ns): (*mut abi::spdk_nvme_qpair, *mut abi::spdk_nvme_ns), at: *mut u8| {
        // SAFETY: the range is the test's, and no command names it now.
        unsafe { at.write_bytes(0, 4096) };
        let (rc, io) = read(&s, q, ns, at.cast(), lba);
        assert_eq!(
            (rc, io.said()),
            (0, (1, 0, 0)),
            "taken, and ended with success"
        );
        // SAFETY: the read ended; the range is the test's.
        let got = unsafe { core::slice::from_raw_parts(at.cast_const(), 4096) };
        got == &want[..]
    };

    // 6 MiB of the test's own, and the 2 MiB-aligned 4 MiB inside: DPDK and SPDK each reach
    // its first 2 MiB.
    let own = w
        .os()
        .mmap_anon(3 * LEN, Prot::READ_WRITE, MapFlags::PRIVATE)
        .expect("6 MiB");
    let at = own.as_ptr().map_addr(|a| a.next_multiple_of(LEN));
    let view = View {
        at: NonNull::new(at).expect("mapped"),
        len: LEN,
    };
    let spec = RegistrationSpec {
        at: view.at,
        len: LEN,
    };

    // DPDK first: the range registered and mapped for the port's device.
    let external = External::register(&d, &eal, view, 4096).expect("registered");
    let mapped = external.dma_map(&d, &port).expect("mapped for the port");
    // SPDK second: the same range joins the map.
    // SAFETY: the range is pinned by the container's map (VA mode) and stays mapped until the
    // end of the test; no command names it when the registration ends.
    let registered = unsafe { Registration::new(&s, &env, spec) }.expect("the range is shared");
    assert_eq!((mapped.sharers(), registered.sharers()), (2, 2));
    assert_eq!(registered.counts(), 1);

    // More than the range, overlapping it: refused before SPDK is called.
    let before = watch.of("spdk.spdk_mem_register").entered;
    // SAFETY: refused before any call.
    let over = unsafe {
        Registration::new(
            &s,
            &env,
            RegistrationSpec {
                at: view_at(at),
                len: 2 * LEN,
            },
        )
    }
    .expect_err("an overlap");
    assert!(matches!(over, RegisterError::Overlaps { .. }), "{over}");
    assert_eq!(watch.of("spdk.spdk_mem_register").entered, before);

    // SPDK's unregister while DPDK maps the range: refused, its unmap would take it from DPDK.
    let registered = registered
        .unregister()
        .expect_err("DPDK still maps the range")
        .into_owner();
    assert!(
        lands((q, ns), at),
        "the drive's write lands while both reach the range"
    );

    // DPDK's mapping dropped: its unmap waits, and the drive's write still lands.
    drop(mapped);
    assert_eq!(registered.sharers(), 1);
    let after_dpdk = lands((q, ns), at);
    assert!(
        after_dpdk,
        "no device write is dropped after DPDK's mapping goes"
    );
    // DPDK's count is parked with the record: SPDK's unregister would unmap before it, and
    // DPDK would keep its record of the map. Refused; the drop runs both, DPDK's first.
    let (registered, parked) = registered
        .unregister()
        .expect_err("DPDK's count is parked")
        .into_parts();
    assert_eq!(parked.raw_os_error(), Some(libc::EBUSY));
    drop(registered);
    let after_first = raw_unmap(&d, &port, at);
    assert_eq!(
        after_first,
        libc::EINVAL,
        "DPDK holds no record of the range (EIO: a stale one)"
    );

    // The other order: SPDK first, then DPDK joins.
    // SAFETY: as above.
    let registered = unsafe { Registration::new(&s, &env, spec) }.expect("registered again");
    let mapped = external.dma_map(&d, &port).expect("DPDK joins the map");
    assert_eq!(mapped.sharers(), 2);
    // SPDK's registration dropped: kept with the record while DPDK maps the range, so it still
    // translates, and the drive's write still lands.
    drop(registered);
    assert_eq!(mapped.sharers(), 1);
    let after_spdk = lands((q, ns), at);
    assert!(
        after_spdk,
        "no device write is dropped after SPDK's registration goes"
    );
    drop(mapped);
    assert_eq!(
        (external.counts(), port.counts()),
        (1, 1),
        "the record is gone, every unmap counted done"
    );
    let after_second = raw_unmap(&d, &port, at);
    assert_eq!(
        after_second,
        libc::EINVAL,
        "no stale record in the other order"
    );
    drop(external);

    // More distinct ranges than DPDK has slots for user maps, each reached by both and let go,
    // the orders alternating: none leaks a slot, so the last map is still made.
    let slots = w
        .os()
        .mmap_anon((CYCLES + 2) * LEN, Prot::READ_WRITE, MapFlags::PRIVATE)
        .expect("the ranges");
    let base = slots.as_ptr().map_addr(|a| a.next_multiple_of(LEN));
    let started = Instant::now();
    for cycle in 0..=CYCLES {
        let at = base.wrapping_add(cycle * LEN);
        let view = View {
            at: view_at(at),
            len: LEN,
        };
        let spec = RegistrationSpec {
            at: view.at,
            len: LEN,
        };
        let external = External::register(&d, &eal, view, 4096).expect("registered");
        let mapped = external
            .dma_map(&d, &port)
            .unwrap_or_else(|e| panic!("cycle {cycle}: DPDK's map: {e}"));
        if cycle == CYCLES {
            // The last: mapped by DPDK after every other range went.
            drop(mapped);
        } else {
            // SAFETY: as above.
            let registered = unsafe { Registration::new(&s, &env, spec) }
                .unwrap_or_else(|e| panic!("cycle {cycle}: SPDK's registration: {e}"));
            if cycle % 2 == 0 {
                drop(registered);
                drop(mapped);
            } else {
                drop(mapped);
                drop(registered);
            }
        }
        drop(external);
        // SAFETY: the range is the test's, and no reach of it is left: its pages are given back.
        let advised = unsafe { libc::madvise(at.cast(), LEN, libc::MADV_DONTNEED) };
        assert_eq!(advised, 0);
    }
    let cycles_took = started.elapsed();
    drop(slots);
    let registers = watch.of("spdk.spdk_mem_register");
    let unregisters = watch.of("spdk.spdk_mem_unregister");
    println!(
        "double map: {port_pci} (DPDK) and {drive_pci} (SPDK) in one container, iova mode \
         {:?}; DPDK then SPDK: one map shared by 2, an overlap refused typed with no call, \
         SPDK's unregister refused EBUSY while DPDK maps it and while DPDK's count is parked, \
         the drive's write landed after DPDK's mapping went ({after_dpdk}); SPDK then DPDK: \
         DPDK joined, the write landed after SPDK's registration went ({after_spdk}); a raw \
         unmap after each answered errno {after_first} and {after_second} (EINVAL: no stale \
         record); {CYCLES} distinct ranges mapped by both and let go, then one more mapped \
         ({cycles_took:?}); spdk_mem_register entered {}, unregister succeeded {}",
        eal.iova_mode(),
        registers.entered,
        unregisters.succeeded,
    );

    // SPDK's own map and unmap of every registered range, at its PCI devices' edges.
    let edges = w
        .os()
        .mmap_anon(4 * LEN, Prot::READ_WRITE, MapFlags::PRIVATE)
        .expect("8 MiB");
    let base = edges.as_ptr().map_addr(|a| a.next_multiple_of(LEN));
    let [first, second, third] = [0, 1, 2].map(|i| view_at(base.wrapping_add(i * LEN)));
    let range = |at| View { at, len: LEN };
    // SAFETY: (each call) as above.
    let register = |at| unsafe { Registration::new(&s, &env, RegistrationSpec { at, len: LEN }) };
    let detaches = || watch.of("spdk.spdk_nvme_detach").entered;
    let before = detaches();

    // The only controller's detach under a shared range: refused to its owner, and waiting
    // when it is dropped, until another attach.
    let registered = register(first).expect("registered beside the controller");
    let external = External::register(&d, &eal, range(first), 4096).expect("registered");
    let mapped = external.dma_map(&d, &port).expect("shared");
    // SAFETY: the pair is live and no command is out.
    unsafe { s.spdk_nvme_ctrlr_free_io_qpair(q) };
    let (ctrlr, why) = ctrlr
        .detach()
        .expect_err("SPDK would unmap the range from the port")
        .into_parts();
    assert_eq!(why.raw_os_error(), Some(libc::EBUSY));
    drop(ctrlr);
    assert_eq!(detaches(), before, "the detach waits");
    // The drive is still attached, so it is not attached again.
    let spec = ControllerSpec {
        trid: &trid,
        opts: None,
    };
    // SAFETY: the env layer is started in this process and world.
    unsafe { Controller::new(&s, &env, spec) }.expect_err("the drive is attached still");
    assert_eq!(detaches(), before);

    // The wait is over with the registration: its program's count, then the port's mapping.
    drop(registered);
    assert_eq!(detaches(), before, "the port still maps the range");
    drop(mapped);
    assert_eq!(detaches(), before + 1, "the registration's end detaches");
    drop(external);
    let after_wait = raw_unmap(&d, &port, first.as_ptr());
    assert_eq!(after_wait, libc::EINVAL, "no stale record");

    // With no controller a registered range may be shared, whichever library came first, and
    // then the first attach is refused before any call, naming it. With the share over, the
    // same attach maps every range.
    let kept = register(second).expect("registered, its map deferred");
    let attaches = || watch.of("spdk.spdk_nvme_connect").entered;
    let before = attaches();
    let refused = |at: NonNull<u8>| {
        let spec = ControllerSpec {
            trid: &trid,
            opts: None,
        };
        // SAFETY: the env layer is started in this process and world.
        let refused = unsafe { Controller::new(&s, &env, spec) }.expect_err("a range is shared");
        assert!(
            matches!(refused, AttachError::RangeShared { at: named, len, .. }
                if (named, len) == (at.addr().get(), LEN)),
            "{refused}"
        );
        let why = refused.into_parts().1.raw_os_error();
        assert_eq!(why, Some(libc::EBUSY));
    };
    let registered = register(first).expect("registered, its map deferred");
    let external = External::register(&d, &eal, range(first), 4096).expect("registered");
    let mapped = external.dma_map(&d, &port).expect("shared");
    refused(first);
    // A fabric's controller has no part in it: the library is asked (nothing listens on port 1).
    let words =
        c"trtype:TCP adrfam:IPv4 traddr:127.0.0.1 trsvcid:1 subnqn:nqn.2016-06.io.spdk:none";
    let mut nowhere = abi::spdk_nvme_transport_id::default();
    // SAFETY: `nowhere` is valid for the write and the words are a C string.
    let parsed = unsafe { s.spdk_nvme_transport_id_parse(&raw mut nowhere, words.as_ptr()) };
    assert_eq!(parsed, 0);
    let spec = ControllerSpec {
        trid: &nowhere,
        opts: None,
    };
    // SAFETY: as above.
    let unanswered = unsafe { Controller::new(&s, &env, spec) }.expect_err("nothing listens");
    assert!(
        matches!(unanswered, AttachError::Refused(_)),
        "{unanswered}"
    );
    assert_eq!(attaches(), before + 1, "the library was asked");
    drop((registered, mapped, external));
    let external = External::register(&d, &eal, range(third), 4096).expect("registered");
    let mapped = external.dma_map(&d, &port).expect("the port's alone");
    let registered = register(third).expect("shared, its map deferred");
    refused(third);
    // Nothing changed: another range is shared after a refusal as before it.
    let beside = External::register(&d, &eal, range(second), 4096).expect("registered");
    let shared = beside.dma_map(&d, &port).expect("shared after the refusal");
    drop((kept, shared, beside));
    let kept = register(second).expect("registered again");
    refused(third);
    drop((registered, mapped, external));
    assert_eq!(attaches(), before + 1, "each refused before any call");
    let alone = register(first).expect("registered before the attach");
    let (ctrlr, q, ns) = attach(&s, &env, &trid);
    let deferred = (
        lands((q, ns), first.as_ptr()),
        lands((q, ns), second.as_ptr()),
    );
    assert_eq!(deferred, (true, true), "the attach mapped every range");
    // Shared now, a range registered before the attach and one after it.
    let external = External::register(&d, &eal, range(first), 4096).expect("registered");
    let mapped = external
        .dma_map(&d, &port)
        .expect("open again after the attach");
    let late = register(third).expect("registered beside the controller");
    assert!(lands((q, ns), third.as_ptr()));
    drop((alone, mapped, external, late));
    // SAFETY: as above.
    unsafe { s.spdk_nvme_ctrlr_free_io_qpair(q) };
    ctrlr
        .detach()
        .expect("the last controller: no range is shared");
    // And open again after the last detach.
    let external = External::register(&d, &eal, range(second), 4096).expect("registered");
    let mapped = external
        .dma_map(&d, &port)
        .expect("open again after the detach");
    refused(second);
    drop((kept, mapped, external));
    println!(
        "double map: the last controller's detach under a shared range: refused EBUSY, waited \
         when dropped until the registration's end (a raw unmap then answered errno \
         {after_wait}), the drive not attached again meanwhile; a range shared with no \
         controller, either library first: the first attach refused EBUSY before any call, and \
         taken once the share was over, the drive's writes landing in both ranges registered \
         before it: {deferred:?}"
    );
    drop((port, pool, plain));
    drop(own);
    drop(edges);
    env.fini().expect("nothing holds the env layer");
    eal.cleanup().expect("nothing holds the EAL");
}

/// The drive attached, with a pair of its own and its first namespace.
fn attach<W: World>(
    s: &Bound<W>,
    env: &Env<W>,
    trid: &abi::spdk_nvme_transport_id,
) -> (
    Controller<W>,
    *mut abi::spdk_nvme_qpair,
    *mut abi::spdk_nvme_ns,
) {
    let spec = ControllerSpec { trid, opts: None };
    // SAFETY: the env layer is started in this process and world.
    let ctrlr = unsafe { Controller::new(s, env, spec) }.expect("the drive attaches");
    // SAFETY: the controller is attached.
    let ns = unsafe { s.spdk_nvme_ctrlr_get_ns(ctrlr.as_ptr(), 1) };
    assert!(!ns.is_null());
    // SAFETY: the controller is attached; default options.
    let q = unsafe { s.spdk_nvme_ctrlr_alloc_io_qpair(ctrlr.as_ptr(), core::ptr::null(), 0) };
    assert!(!q.is_null());
    (ctrlr, q, ns)
}

/// A raw `rte_dev_dma_unmap` of the 2 MiB at `at` for `port`'s device: 0, or the
/// `rte_errno` it left.
fn raw_unmap<W: World>(d: &dpdk_common::Bound<W>, port: &Port<W>, at: *mut u8) -> c_int {
    let mut info = devlib_dpdk::abi::rte_eth_dev_info::default();
    // SAFETY: the port is started and `info` is valid for the write.
    let got = unsafe { d.rte_eth_dev_info_get(port.id(), &raw mut info) };
    assert_eq!(got, 0);
    // SAFETY: the device is the started port's; no reach of the range is left, so whatever
    // the unmap finds, no device uses the range.
    let answer = unsafe { d.rte_dev_dma_unmap(info.device, at.cast(), at.addr() as u64, LEN) };
    if answer == 0 {
        0
    } else {
        devlib_dpdk::errno(d.world()).expect("the word is found")
    }
}

/// The address `at` as the first byte of a spec.
fn view_at(at: *mut u8) -> NonNull<u8> {
    NonNull::new(at).expect("mapped")
}

/// 2 MiB of the test's own mapping, handed to DPDK: the test keeps the mapping, and unmaps it
/// only after DPDK's registration is gone.
#[derive(Debug)]
struct View {
    at: NonNull<u8>,
    len: usize,
}

// SAFETY: the view names memory of the process, not of a thread.
unsafe impl Send for View {}
// SAFETY: as above; `&View` reads only the address and the length.
unsafe impl Sync for View {}

impl Leak for View {}

impl Mapping for View {
    fn as_ptr(&self) -> *mut u8 {
        self.at.as_ptr()
    }

    fn len(&self) -> usize {
        self.len
    }

    unsafe fn zero(&self, range: core::ops::Range<usize>) {
        assert!(range.end <= self.len, "inside the view");
        // SAFETY: the range is inside the view.
        let from = unsafe { self.at.as_ptr().add(range.start) };
        // SAFETY: as above; the caller keeps every other access out.
        unsafe { from.write_bytes(0, range.len()) };
    }
}

// SAFETY: the run is inside the test's mapping, which is unmapped only after the last holder of
// the view (DPDK's registration) is gone, and nothing else changes its protection or pages.
unsafe impl Mapped for View {}
