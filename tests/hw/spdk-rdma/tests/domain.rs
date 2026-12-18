//! SPDK's NVMe RDMA transport, initiator side, against SPDK's own target behind the other port
//! of a cabled pair: a memory domain's translation honoured, and a reset not made through
//! devlib (as an application's timeout handler makes one) moving no epoch.
//!
//! The capability is probed first: the controller must offer an RDMA memory domain
//! (`spdk_nvme_ctrlr_get_memory_domains`), whose context names the protection domain the
//! transport posts in. Where it offers none, the test says so and passes.
//!
//! 1. The program's own memory, never registered with the env layer, is registered with the
//!    card through devlib-ibverbs at an iova of its own (`ibv_reg_mr_iova2`), unlike its
//!    address. A `MemoryDomain` answers each translation with that iova and the keys. A write
//!    and a read through the domain (`spdk_nvme_ns_cmd_write_ext`, `read_ext`) reach the
//!    namespace and come back, which they can only do if the transport posted the iova: the
//!    far end's RDMA read and write name the region by it. The same memory with no domain is
//!    refused, and (where `DEVLIB_DOMAIN_CONTROL` is set) a domain that answers the address
//!    instead of the iova fails the command.
//! 2. A read is out on a pair when the far end stops (`SIGSTOP`); the controller's timeout
//!    callback is told; the program then resets the controller with the raw row, as SPDK's
//!    bdev layer does on a timeout, not through `Controller::reset`. The read ends
//!    `DestroyAcked` (over a fabric the teardown is the word), and the epoch does not move.
//!
//! What it does: NVMe commands over RDMA between this machine's cabled ports, to the
//! namespace the target serves, inside the blocks it is given. It changes no setting of a
//! device, port or driver. `crates/devlib-spdk/tests/fabrics.sh` starts the target behind the
//! left port and this test behind the right (`FABRICS_PACKAGE=spdk-rdma FABRICS_TEST=domain`).

#![cfg(feature = "test_hw")]

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
#[path = "../../../../crates/devlib-spdk/tests/common/mod.rs"]
mod common;

use core::cell::Cell;
use core::ffi::{c_int, c_void};
use core::ptr::{NonNull, null_mut};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use common::{Bound, spdk, start_env};
use devlib::lease::{Ended, Leases, Polled};
use devlib::test_util::{Watch, absent};
use devlib_ibverbs::abi::ibv_access_flags as access;
use devlib_spdk::abi;
use devlib_spdk::{
    Blocks, Completion, Controller, ControllerSpec, Dma, DmaSpec, IoBuffer, MemoryDomain,
    QueuePair, QueuePairSpec, Translate, Translation,
};
use worldports::{Booked, World};
use worldports_host::observed;

const NQN: &str = "nqn.2016-06.io.spdk:devlib";
const LIMIT: Duration = Duration::from_secs(10);
const MIB2: usize = 1 << 21;
/// The iova the program's memory is registered at: far from any address of this process.
const IOVA: u64 = 0x7a_0000_0000;

/// The card's entries this test calls.
/// The floor is the node that brought registrations at an iova of the caller's.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:iova-mr" = devlib::Version::node("IBVERBS_1.8")))]
struct Verbs {
    ibv_reg_mr_iova2: _,
    ibv_dereg_mr: _,
}

static TIMED_OUT: AtomicBool = AtomicBool::new(false);

/// One command: how often its callback ran, and with what status.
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

unsafe extern "C" fn timed_out(
    _: *mut c_void,
    _: *mut abi::spdk_nvme_ctrlr,
    _: *mut abi::spdk_nvme_qpair,
    _: u16,
) {
    TIMED_OUT.store(true, Ordering::Relaxed);
}

/// The program's region: its address, the iova the card knows it by, and the keys.
struct Region {
    base: usize,
    len: usize,
    iova: u64,
    lkey: u32,
    rkey: u32,
    /// Answers the address in place of the iova: the wrong answer, for the control.
    by_address: bool,
    asked: AtomicU32,
}

// SAFETY: every answer names the one registration of the domain's protection domain, which
// covers the whole region, and only memory the test lends to the command for its life.
unsafe impl Translate for Region {
    fn translate(&self, addr: NonNull<u8>, len: usize) -> Option<Translation> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        let offset = addr.as_ptr().addr().checked_sub(self.base)?;
        (offset + len <= self.len).then(|| Translation {
            iova: if self.by_address {
                addr.as_ptr().addr() as u64
            } else {
                self.iova + offset as u64
            },
            lkey: self.lkey,
            rkey: self.rkey,
        })
    }
}

/// A controller of the target at `here`. The target may still be starting: a failed
/// connect is tried again, for a while.
fn connect<W: World>(
    s: &Bound<W>,
    env: &devlib_spdk::Env<W>,
    here: &abi::spdk_nvme_transport_id,
) -> Option<Controller<W>> {
    let until = Instant::now() + LIMIT;
    loop {
        // SAFETY: the env layer is started in this process and world.
        let made = unsafe {
            Controller::new(
                s,
                env,
                ControllerSpec {
                    trid: here,
                    opts: None,
                },
            )
        };
        match made {
            Ok(ctrlr) => return Some(ctrlr),
            Err(_) if Instant::now() < until => thread::sleep(Duration::from_millis(200)),
            Err(_) => return None,
        }
    }
}

/// A transport id over RDMA.
fn trid<W: World>(s: &Bound<W>, addr: &str, port: &str) -> abi::spdk_nvme_transport_id {
    let words = CString::new(format!(
        "trtype:RDMA adrfam:IPv4 traddr:{addr} trsvcid:{port} subnqn:{NQN}"
    ))
    .expect("no NUL");
    let mut trid = abi::spdk_nvme_transport_id::default();
    // SAFETY: `trid` is valid for the write and the words are a C string.
    let parsed = unsafe { s.spdk_nvme_transport_id_parse(&raw mut trid, words.as_ptr()) };
    assert_eq!(parsed, 0);
    trid
}

/// The target's process id, where the script's file names a running `nvmf_tgt`.
fn target(dir: &Path) -> Option<libc::pid_t> {
    let pid: libc::pid_t = std::fs::read_to_string(dir.join("target.pid"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    (exe.file_name()? == "nvmf_tgt").then_some(pid)
}

fn signal(pid: libc::pid_t, signal: c_int) {
    // SAFETY: the process is this run's own target: its executable was checked by `target`.
    assert_eq!(unsafe { libc::kill(pid, signal) }, 0);
}

/// 2 MiB of the program's own memory on a 2 MiB boundary, never unmapped: not the env layer's.
fn plain() -> *mut u8 {
    // SAFETY: an anonymous private mapping, which touches nothing that exists.
    let map = unsafe {
        libc::mmap(
            null_mut(),
            2 * MIB2,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    assert_ne!(map, libc::MAP_FAILED);
    map.cast::<u8>().map_addr(|at| at.next_multiple_of(MIB2))
}

/// Polls the admin queue and the pair until `io` has ended.
fn finish<W: World>(
    s: &Bound<W>,
    c: *mut abi::spdk_nvme_ctrlr,
    q: *mut abi::spdk_nvme_qpair,
    io: &Io,
) {
    let until = Instant::now() + LIMIT;
    while io.ran.get() == 0 {
        // SAFETY: the controller is attached, the pair is live, and this thread is theirs.
        let admin = unsafe { s.spdk_nvme_ctrlr_process_admin_completions(c) };
        // SAFETY: as above.
        let got = unsafe { s.spdk_nvme_qpair_process_completions(q, 0) };
        assert!(admin >= 0 && got >= 0, "a queue failed: {admin} {got}");
        assert!(Instant::now() < until, "no completion within {LIMIT:?}");
    }
}

/// 4 KiB of the test's own memory, which the env layer does not know: lent to the typed pair,
/// reached by the device only through the domain.
struct OwnPage(*mut u8);

// SAFETY: nothing books the page.
unsafe impl Booked for OwnPage {
    fn mark_posted(&mut self) {}
    fn unpost(&mut self) {}
}

// SAFETY: the page is inside the test's 2 MiB mapping, which stays mapped for the process; the
// device reaches it through the domain's translation of the region that covers it.
unsafe impl IoBuffer for OwnPage {
    fn as_mut_ptr(&mut self) -> *mut c_void {
        self.0.cast()
    }
    fn len(&self) -> usize {
        4096
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one process, one start of the env layer"
)]
#[test]
fn a_memory_domains_iova_is_honoured_and_a_reset_not_made_through_devlib_moves_no_epoch() {
    let var = |name: &str| std::env::var(name).ok();
    let (Some(peer), Some(port), Some(dir)) = (
        var("DEVLIB_PAIR_PEER_ADDR"),
        var("DEVLIB_FABRICS_PORT"),
        var("DEVLIB_FABRICS_DIR").map(PathBuf::from),
    ) else {
        return absent("no cabled RDMA pair (run crates/devlib-spdk/tests/fabrics.sh)");
    };
    let watch = Watch::family("spdk");
    let w = observed! { observer: watch.clone() };
    let Some(s) = spdk(&w) else { return };
    let env = start_env(&s, c"devlib-spdk-rdma");
    let here = trid(&s, &peer, &port);
    let Some(ctrlr) = connect(&s, &env, &here) else {
        return absent(&format!("no NVMe-oF target at {peer}:{port}"));
    };
    let c = ctrlr.as_ptr();
    // SAFETY: the controller is attached.
    let ns = unsafe { s.spdk_nvme_ctrlr_get_ns(c, 1) };
    assert!(!ns.is_null());
    // SAFETY: the namespace is the attached controller's.
    let sectors = unsafe { s.spdk_nvme_ns_get_num_sectors(ns) };
    // SAFETY: as above.
    let sector = unsafe { s.spdk_nvme_ns_get_sector_size(ns) };
    assert_eq!(sector, 512, "the test writes 512-byte blocks");

    // The capability: the transport's own domain, and the protection domain it names.
    let mut domains = [null_mut(); 4];
    // SAFETY: the controller is attached; the array holds four.
    let offered = unsafe { s.spdk_nvme_ctrlr_get_memory_domains(c, domains.as_mut_ptr(), 4) };
    // SAFETY: a domain the controller answered is live while it is attached.
    let kind =
        (offered >= 1).then(|| unsafe { s.spdk_memory_domain_get_dma_device_type(domains[0]) });
    if kind != Some(abi::spdk_dma_device_type::TYPE_RDMA) {
        return absent(&format!(
            "the controller offers no RDMA memory domain ({offered} domain(s), kind {kind:?})"
        ));
    }
    // SAFETY: as above; an RDMA domain's context is a `spdk_memory_domain_rdma_ctx`.
    let ctx = unsafe { s.spdk_memory_domain_get_context(domains[0]) };
    // SAFETY: the domain's context, good while the domain is.
    let rdma = unsafe { (*ctx).user_ctx }.cast::<abi::spdk_memory_domain_rdma_ctx>();
    // SAFETY: an RDMA domain's user context is a `spdk_memory_domain_rdma_ctx`.
    let pd = unsafe { (*rdma).ibv_pd };
    assert!(!pd.is_null());

    let verbs = Verbs::resolve(&w).expect("libibverbs resolves");
    let own = plain();
    let rights = (access::LOCAL_WRITE | access::REMOTE_WRITE | access::REMOTE_READ).0;
    // SAFETY: the protection domain is the transport's, live while the controller is
    // attached; the 2 MiB stay mapped for the process, and the region is deregistered below.
    let mr = unsafe { verbs.ibv_reg_mr_iova2(pd.cast(), own.cast(), MIB2, IOVA, rights) };
    assert!(!mr.is_null(), "the region registers at its own iova");
    // SAFETY: the region was registered just now.
    let mr_now = unsafe { &*mr };
    let (lkey, rkey) = (mr_now.lkey, mr_now.rkey);
    let region = |by_address| Region {
        base: own.addr(),
        len: MIB2,
        iova: IOVA,
        lkey,
        rkey,
        by_address,
        asked: AtomicU32::new(0),
    };
    // SAFETY: the protection domain outlives the domain (both end before the detach), and
    // nothing holds the domain when it is dropped.
    let domain =
        unsafe { MemoryDomain::new(&s, pd, c"devlib-rdma-iova", region(false)) }.expect("a domain");

    let mut qopts = abi::spdk_nvme_io_qpair_opts::default();
    // SAFETY: the controller is attached and `qopts` is valid for a write of its size.
    unsafe {
        s.spdk_nvme_ctrlr_get_default_io_qpair_opts(
            c,
            &raw mut qopts,
            size_of::<abi::spdk_nvme_io_qpair_opts>(),
        );
    }
    // A short queue, as devlib-spdk's fabrics test: the E810's provider refuses the target's
    // queue pair for the default depth.
    qopts.io_queue_size = 8;
    qopts.io_queue_requests = 16;
    let spec = QueuePairSpec {
        controller: &ctrlr,
        opts: Some(&qopts),
    };
    // The commands below bring their own callbacks: the pair lends nothing of its own.
    // SAFETY: this thread alone uses the pair, and every `Io` outlives its command.
    let mut raw = unsafe { QueuePair::polled(&s, spec, Leases::<u32, 1, Completion>::new()) }
        .expect("a pair");
    let q = raw.as_ptr();
    // SAFETY: (for each slice of `own` below) the mapping is this test's, 2 MiB, and no
    // command names it while the slice is used.
    let bytes = || unsafe { core::slice::from_raw_parts_mut(own, 4096) };
    for (i, b) in bytes().iter_mut().enumerate() {
        *b = u8::try_from(i % 251).expect("below 251");
    }
    bytes()[..13].copy_from_slice(b"SPX 4500 call");
    let pattern = bytes().to_vec();
    let lba = sectors - 64;
    let mut with = abi::spdk_nvme_ns_cmd_ext_io_opts::sized();
    with.memory_domain = domain.as_ptr();
    with.memory_domain_ctx = domain.context();

    // No domain: the env layer does not know the memory, and the transport refuses it.
    let io = Io::default();
    let mut none = abi::spdk_nvme_ns_cmd_ext_io_opts::sized();
    // SAFETY: the pair and namespace are live; `own` is 8 blocks the command may read.
    let refused = unsafe {
        s.spdk_nvme_ns_cmd_write_ext(ns, q, own.cast(), lba, 8, done, io.arg(), &raw mut none)
    };
    assert_eq!(
        (refused, io.ran.get()),
        (-1, 0),
        "memory the transport has no key for"
    );

    // Through the domain: written at the iova, read back plainly, then read at the iova.
    let io = Io::default();
    let asked = Instant::now();
    // SAFETY: as above; the domain's translation names the region's registration.
    let rc = unsafe {
        s.spdk_nvme_ns_cmd_write_ext(ns, q, own.cast(), lba, 8, done, io.arg(), &raw mut with)
    };
    assert_eq!(rc, 0);
    finish(&s, c, q, &io);
    let write_took = asked.elapsed();
    assert!(!io.status.get().is_error(), "{:?}", io.said());
    let page = DmaSpec {
        len: 4096,
        align: 4096,
        node: None,
    };
    // SAFETY: the buffer is left alone while a command names it.
    let mut back = unsafe { Dma::new(&s, page) }.expect("memory");
    let io = Io::default();
    // SAFETY: as above; `back` is the env layer's.
    let rc =
        unsafe { s.spdk_nvme_ns_cmd_read(ns, q, back.as_mut_ptr(), lba, 8, done, io.arg(), 0) };
    assert_eq!(rc, 0);
    finish(&s, c, q, &io);
    assert_eq!(
        back.as_slice(),
        &pattern[..],
        "the domain's write reached the namespace"
    );
    bytes().fill(0);
    let io = Io::default();
    // SAFETY: as the write through the domain.
    let rc = unsafe {
        s.spdk_nvme_ns_cmd_read_ext(ns, q, own.cast(), lba, 8, done, io.arg(), &raw mut with)
    };
    assert_eq!(rc, 0);
    finish(&s, c, q, &io);
    assert_eq!(
        bytes(),
        &pattern[..],
        "the domain's read landed at the iova"
    );
    let translations = domain.translator().asked.load(Ordering::Relaxed);
    assert_eq!(translations, 2, "one translation a command");

    // The typed path: the controller's domain probed, and a write and a read through the
    // domain on a polled pair that lends the program's own page.
    let probed = ctrlr.rdma_domain(&s).expect("the domain probed above");
    assert_eq!(probed.pd().as_ptr(), pd);
    let spec = QueuePairSpec {
        controller: &ctrlr,
        opts: Some(&qopts),
    };
    // SAFETY: this thread alone uses the pair.
    let mut typed = unsafe { QueuePair::polled(&s, spec, Leases::<OwnPage, 2, Completion>::new()) }
        .expect("a pair");
    let at = Blocks {
        ns,
        lba,
        count: 8,
        flags: 0,
    };
    let typed_end = |typed: &mut QueuePair<_, OwnPage, Polled, 2>| {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            // SAFETY: the pair is this thread's.
            let got = unsafe { typed.poll(&s, 0) };
            assert!(got >= 0, "the pair failed: {got}");
            if let Some(ended) = typed.next() {
                return ended;
            }
            assert!(Instant::now() < until, "no completion within 10 s");
        }
    };
    // SAFETY: the domain's translation names the region's registration, which covers the
    // page, and the domain outlives the command.
    unsafe { typed.write_in(&s, at, &domain, OwnPage(own)) }.expect("queued");
    let (_, wrote) = typed_end(&mut typed);
    bytes().fill(0);
    // SAFETY: as above.
    unsafe { typed.read_in(&s, at, &domain, OwnPage(own)) }.expect("queued");
    let (_, read) = typed_end(&mut typed);
    assert!(!wrote.status().is_error() && !read.status().is_error());
    assert_eq!(bytes(), &pattern[..], "the typed read landed at the iova");
    let typed_translations = domain.translator().asked.load(Ordering::Relaxed) - translations;
    assert_eq!(typed_translations, 2);
    typed.finish();

    // 2. A reset not made through devlib: the far end stops with a read out, the timeout
    // callback is told, and the program resets the controller with the raw row.
    let tgt = target(&dir).expect("the script's target");
    // SAFETY: the buffer is left alone while a command names it.
    let lent = unsafe { Dma::new(&s, page) }.expect("memory");
    let spec = QueuePairSpec {
        controller: &ctrlr,
        opts: Some(&qopts),
    };
    // SAFETY: this thread alone uses the pair.
    let mut pair = unsafe { QueuePair::polled(&s, spec, Leases::<Dma<_>, 4, Completion>::new()) }
        .expect("a pair");
    // SAFETY: the callback is sound on this thread and takes no argument.
    unsafe {
        s.spdk_nvme_ctrlr_register_timeout_callback(
            c,
            1_000_000,
            1_000_000,
            Some(timed_out),
            null_mut(),
        );
    }
    signal(tgt, libc::SIGSTOP);
    let at = Blocks {
        ns,
        lba,
        count: 8,
        flags: 0,
    };
    // SAFETY: the pair is this thread's; the namespace is its controller's.
    unsafe { pair.read(&s, at, lent) }.expect("queued");
    let stopped = Instant::now();
    while !TIMED_OUT.load(Ordering::Relaxed) {
        // SAFETY: as above.
        let admin = unsafe { s.spdk_nvme_ctrlr_process_admin_completions(c) };
        // SAFETY: as above.
        let polled = (admin, unsafe { pair.poll(&s, 0) });
        assert!(polled.0 >= 0 && polled.1 >= 0, "{polled:?}");
        assert!(stopped.elapsed() < LIMIT, "no timeout told");
        thread::sleep(Duration::from_millis(1));
    }
    let told = stopped.elapsed();
    // SAFETY: a null callback turns it off.
    unsafe { s.spdk_nvme_ctrlr_register_timeout_callback(c, 0, 0, None, null_mut()) };
    let (epoch, started) = (ctrlr.epoch(), ctrlr.resets_started());
    let asked = Instant::now();
    // SAFETY: no other thread uses the controller or its pairs; the pairs' doors are open
    // for the callbacks the teardown runs (the raw pair's commands have all ended).
    let first = pair.during(|| unsafe { s.spdk_nvme_ctrlr_reset(c) });
    let first_took = asked.elapsed();
    // The controller failed with the far end stopped: its admin queue's connection, which
    // SPDK answers the memory domain from, is gone, and the ask answers `None`, no call.
    // SAFETY: the controller is attached.
    let failed = unsafe { s.spdk_nvme_ctrlr_is_failed(c) };
    let during = ctrlr.rdma_domain(&s);
    assert_eq!(
        during.is_none(),
        failed,
        "no domain from a failed controller"
    );
    signal(tgt, libc::SIGCONT);
    let mut again = first;
    let until = Instant::now() + LIMIT;
    while again != 0 {
        assert!(Instant::now() < until, "no reset within {LIMIT:?}: {again}");
        thread::sleep(Duration::from_millis(100));
        // SAFETY: as above.
        again = pair.during(|| unsafe { s.spdk_nvme_ctrlr_reset(c) });
    }
    let until = Instant::now() + LIMIT;
    let ended = loop {
        // SAFETY: the pair is this thread's.
        if unsafe { pair.poll(&s, 0) } < 0 {
            // SAFETY: as above.
            let _ = unsafe { pair.reconnect(&s) };
        }
        if let Some((_, completion)) = pair.next() {
            break completion;
        }
        assert!(Instant::now() < until, "the read never ended");
    };
    assert_eq!(
        ended.ended(),
        Ended::DestroyAcked,
        "over a fabric the teardown is the word"
    );
    assert_eq!(
        (ctrlr.epoch(), ctrlr.resets_started()),
        (epoch, started),
        "a reset not made through devlib moves no epoch and counts nothing"
    );

    // The first pair was disconnected by the reset: connected again, and the namespace
    // asked for again.
    // A reconnect before the pair has noticed does nothing: it is polled first.
    // SAFETY: the pair is this thread's.
    let noticed = unsafe { s.spdk_nvme_qpair_process_completions(q, 0) };
    let until = Instant::now() + LIMIT;
    // SAFETY: the pair is this thread's (each try).
    while unsafe { raw.reconnect(&s) } != 0 {
        assert!(Instant::now() < until, "the first pair never reconnected");
        thread::sleep(Duration::from_millis(50));
    }
    // SAFETY: as above.
    let back_up = unsafe { s.spdk_nvme_qpair_process_completions(q, 0) };
    assert!(
        back_up >= 0,
        "the first pair is back: {noticed} then {back_up}"
    );
    // SAFETY: the controller is attached.
    let ns = unsafe { s.spdk_nvme_ctrlr_get_ns(c, 1) };
    println!(
        "fabrics: memory domain: {offered} domain(s) offered, RDMA; the program's memory at iova \
         {IOVA:#x} (address {own:p}): refused with no domain ({refused}); written {write_took:?} \
         and read through the domain, {translations} translations, read back equal; the \
         typed pair's write_in and read_in the same, {typed_translations} translations. Reset not made through devlib: timeout told after {told:?}, \
         reset answered {first} with the target stopped ({first_took:?}; controller failed \
         {failed}, domain asked then {}), then 0; the read \
         ended {:?}, epoch {} and resets started {} unchanged",
        if during.is_some() { "answered" } else { "None" },
        ended.ended(),
        ctrlr.epoch(),
        ctrlr.resets_started()
    );
    // 3. A disconnect made through the raw row, on a fresh controller never asked: SPDK
    // marks no failure, and its own answer would read the admin connection that is gone. The
    // ask sees the admin queue's reason and answers `None`, with no call of SPDK's.
    let fresh = connect(&s, &env, &here).expect("a second controller");
    let f = fresh.as_ptr();
    let before = watch.of("spdk.spdk_nvme_ctrlr_get_memory_domains").entered;
    // SAFETY: no other thread uses the fresh controller, which has no pair; after it, the
    // only calls made on it are `rdma_domain` and the drop (`Controller::as_ptr`).
    let disconnected = unsafe { s.spdk_nvme_ctrlr_disconnect(f) };
    assert_eq!(disconnected, 0, "the raw disconnect");
    // SAFETY: the controller is attached.
    let reason = unsafe { s.spdk_nvme_ctrlr_get_admin_qp_failure_reason(f) };
    // SAFETY: as above.
    let fresh_failed = unsafe { s.spdk_nvme_ctrlr_is_failed(f) };
    assert_eq!(
        (reason, fresh_failed),
        (abi::spdk_nvme_qp_failure_reason::LOCAL, false),
        "a disconnect marks the admin queue, not the controller"
    );
    assert!(
        fresh.rdma_domain(&s).is_none(),
        "no domain from a disconnected admin queue"
    );
    assert_eq!(
        watch.of("spdk.spdk_nvme_ctrlr_get_memory_domains").entered,
        before,
        "SPDK is not asked"
    );
    let dropped = Instant::now();
    drop(fresh);
    println!(
        "fabrics: raw disconnect: admin queue reason {reason:?}, controller failed \
         {fresh_failed}, domain None with no ask; detached in {:?}",
        dropped.elapsed()
    );
    // The control, only where asked (`DEVLIB_DOMAIN_CONTROL`): a domain that answers the address in
    // place of the iova names memory the region does not cover at those addresses.
    // A command the far end cannot complete ends in a failed RDMA completion, and in SPDK
    // 26.01 a poll that reaps one uses memory it has just freed (SPDK issue 3830): on the E810
    // the process dies, on the ConnectX-6 Lx it lived. So it runs last, after the results
    // are printed, and only where asked.
    if std::env::var_os("DEVLIB_DOMAIN_CONTROL").is_none_or(|v| v.is_empty()) {
        drop((pair, raw, domain));
        // SAFETY: no command names the region, and the domain is gone.
        assert_eq!(unsafe { verbs.ibv_dereg_mr(mr) }, 0);
        return;
    }
    // SAFETY: as the first domain.
    let wrong = unsafe { MemoryDomain::new(&s, pd, c"devlib-rdma-by-address", region(true)) }
        .expect("a domain");
    let mut by_address = abi::spdk_nvme_ns_cmd_ext_io_opts::sized();
    by_address.memory_domain = wrong.as_ptr();
    by_address.memory_domain_ctx = wrong.context();
    let io = Io::default();
    // SAFETY: as the write through the domain: the far end's access is refused by the card.
    let rc = unsafe {
        s.spdk_nvme_ns_cmd_write_ext(
            ns,
            q,
            own.cast(),
            lba,
            8,
            done,
            io.arg(),
            &raw mut by_address,
        )
    };
    let until = Instant::now() + LIMIT;
    let mut failed = None;
    while rc == 0 && io.ran.get() == 0 && failed.is_none() {
        // SAFETY: as `finish`.
        let admin = unsafe { s.spdk_nvme_ctrlr_process_admin_completions(c) };
        // SAFETY: as above.
        let got = unsafe { s.spdk_nvme_qpair_process_completions(q, 0) };
        if admin < 0 || got < 0 {
            failed = Some((admin, got));
        }
        assert!(Instant::now() < until, "the control never ended");
    }
    let control = (rc, io.said(), failed);
    assert!(
        rc != 0 || io.status.get().is_error() || failed.is_some(),
        "an address the region does not cover by its iova must not work: {control:?}"
    );
    println!("fabrics: memory domain control: answered by address, {control:?}");
    drop((wrong, pair, raw, domain));
    // SAFETY: no command names the region, and both domains are gone.
    assert_eq!(unsafe { verbs.ibv_dereg_mr(mr) }, 0);
    drop(ctrlr);
}
