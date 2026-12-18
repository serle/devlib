//! NVMe over RDMA between the two ports of a cabled pair, against SPDK's own target behind the
//! other port: what TCP on loopback forgives and RDMA does not (a buffer that is no DMA memory,
//! an admin queue nobody polls), and what a far end that dies, hangs and comes back looks like.
//!
//! Behind `test_hw`: it sends NVMe commands over RDMA between this machine's own cabled ports,
//! to a namespace backed by memory. It changes no device, port or driver setting, takes no
//! link down and touches no drive. `tests/fabrics.sh` starts the target behind the left port
//! and this test behind the right, and tells it where things are:
//!
//! | Variable | What it holds |
//! |---|---|
//! | `DEVLIB_PAIR_ADDR`, `DEVLIB_PAIR_PEER_ADDR` | this port's IP address and the target's |
//! | `DEVLIB_FABRICS_PORT` | the target's port |
//! | `DEVLIB_FABRICS_DIR` | a folder with `target.pid`, the target's process id; a file `again` made there asks the script for a new target |
//!
//! One rule shapes the cases that lose the far end. In SPDK 26.01 a poll of an I/O pair that
//! reaps a command the card gave up on uses memory it has just freed, on any RDMA card. So
//! the test polls the admin queue, which is what learns that the far end is gone, before the
//! pair, and neither polls the pair nor submits to the controller once a poll or a submit has
//! answered `-ENXIO`.
//!
//! The env layer starts once per process, so this file is one test. Without the variables it
//! says so and passes.

#![cfg(feature = "test_hw")]

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::cell::Cell;
use core::ffi::{c_int, c_void};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::ffi::CString;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::{Bound, spdk, start_env};
use devlib::lease::Leases;
use devlib::test_util::{Watch, absent};
use devlib_spdk::abi::{self, spdk_nvme_generic_command_status_code as sc};
use devlib_spdk::{Completion, Controller, ControllerSpec, Dma, DmaSpec, QueuePair, QueuePairSpec};
use worldports::World;
use worldports_host::observed;

const NQN: &str = "nqn.2016-06.io.spdk:devlib";
const DISCOVERY: &str = "nqn.2014-08.org.nvmexpress.discovery";
/// No wait here is longer, but the two that say so.
const LIMIT: Duration = Duration::from_secs(10);
const ENXIO: c_int = -6;
const MIB2: usize = 1 << 21;

/// Whether the thread is inside a poll, and which thread that is.
static IN_POLL: AtomicBool = AtomicBool::new(false);
static OUTSIDE: AtomicU32 = AtomicU32::new(0);
static IO_TIMEOUTS: AtomicU32 = AtomicU32::new(0);
static ADMIN_TIMEOUTS: AtomicU32 = AtomicU32::new(0);
static PROBED: AtomicU32 = AtomicU32::new(0);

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

    fn ended(&self) -> (u32, u32) {
        (self.ran.get(), u32::from(self.status.get().sc()))
    }
}

unsafe extern "C" fn done(ctx: *mut c_void, cpl: *const abi::spdk_nvme_cpl) {
    if !IN_POLL.load(Ordering::Relaxed) {
        OUTSIDE.fetch_add(1, Ordering::Relaxed);
    }
    // SAFETY: `ctx` is the `Io` its command was submitted with, which outlives the command.
    let io = unsafe { &*ctx.cast::<Io>() };
    io.ran.set(io.ran.get() + 1);
    // SAFETY: the completion is valid during the call.
    let cpl = unsafe { &*cpl };
    io.status.set(cpl.status());
}

unsafe extern "C" fn timed_out(
    _: *mut c_void,
    _: *mut abi::spdk_nvme_ctrlr,
    qpair: *mut abi::spdk_nvme_qpair,
    _: u16,
) {
    let which = if qpair.is_null() {
        &ADMIN_TIMEOUTS
    } else {
        &IO_TIMEOUTS
    };
    which.fetch_add(1, Ordering::Relaxed);
}

unsafe extern "C" fn probed(
    _: *mut c_void,
    _: *const abi::spdk_nvme_transport_id,
    _: *mut abi::spdk_nvme_ctrlr_opts,
) -> bool {
    PROBED.fetch_add(1, Ordering::Relaxed);
    true
}

unsafe extern "C" fn attached(
    found: *mut c_void,
    _: *const abi::spdk_nvme_transport_id,
    ctrlr: *mut abi::spdk_nvme_ctrlr,
    _: *const abi::spdk_nvme_ctrlr_opts,
) {
    // SAFETY: `found` is the list the probe was given, used by this thread alone.
    let found = unsafe { &mut *found.cast::<Vec<*mut abi::spdk_nvme_ctrlr>>() };
    found.push(ctrlr);
}

/// The test's handles: a controller, a pair of it and a namespace of it, all live, used by
/// this thread alone. Every call below relies on that and on nothing else.
struct Rig<'a, W: World> {
    s: &'a Bound<W>,
    c: *mut abi::spdk_nvme_ctrlr,
    q: *mut abi::spdk_nvme_qpair,
    ns: *mut abi::spdk_nvme_ns,
}

impl<W: World> Rig<'_, W> {
    fn read(&self, to: *mut c_void, lba: u64, io: &Io) -> c_int {
        // SAFETY: the rig's handles are live; `to` is 8 blocks the caller leaves alone until
        // the callback has run, and `io` outlives the command.
        unsafe {
            self.s
                .spdk_nvme_ns_cmd_read(self.ns, self.q, to, lba, 8, done, io.arg(), 0)
        }
    }

    fn write(&self, from: *mut c_void, lba: u64, io: &Io) -> c_int {
        // SAFETY: as `read`.
        unsafe {
            self.s
                .spdk_nvme_ns_cmd_write(self.ns, self.q, from, lba, 8, done, io.arg(), 0)
        }
    }

    fn poll(&self, most: u32) -> i32 {
        IN_POLL.store(true, Ordering::Relaxed);
        // SAFETY: the pair is live and this thread's.
        let got = unsafe { self.s.spdk_nvme_qpair_process_completions(self.q, most) };
        IN_POLL.store(false, Ordering::Relaxed);
        got
    }

    fn admin(&self) -> i32 {
        IN_POLL.store(true, Ordering::Relaxed);
        // SAFETY: the controller is attached, and this thread polls its admin queue.
        let got = unsafe { self.s.spdk_nvme_ctrlr_process_admin_completions(self.c) };
        IN_POLL.store(false, Ordering::Relaxed);
        got
    }

    /// Polls both queues until `io`'s callback has run: how many polls of the pair.
    fn finish(&self, io: &Io, limit: Duration) -> u32 {
        let until = Instant::now() + limit;
        let mut polls = 0;
        while io.ran.get() == 0 {
            let admin = self.admin();
            assert!(admin >= 0, "the controller failed: {admin}");
            let got = self.poll(0);
            assert!(got >= 0, "the pair failed: {got}");
            polls += 1;
            assert!(Instant::now() < until, "no completion within {limit:?}");
        }
        polls
    }

    fn reset(&self) -> c_int {
        // SAFETY: no other thread uses the controller or its pair.
        unsafe { self.s.spdk_nvme_ctrlr_reset(self.c) }
    }

    fn reconnect(&self) -> c_int {
        // SAFETY: the pair is live and this thread's.
        unsafe { self.s.spdk_nvme_ctrlr_reconnect_io_qpair(self.q) }
    }
}

/// A transport id over RDMA.
fn trid<W: World>(s: &Bound<W>, addr: &str, port: &str, nqn: &str) -> abi::spdk_nvme_transport_id {
    let words = CString::new(format!(
        "trtype:RDMA adrfam:IPv4 traddr:{addr} trsvcid:{port} subnqn:{nqn}"
    ))
    .expect("no NUL");
    let mut trid = abi::spdk_nvme_transport_id::default();
    // SAFETY: `trid` is valid for the write and the words are a C string.
    let parsed = unsafe { s.spdk_nvme_transport_id_parse(&raw mut trid, words.as_ptr()) };
    assert_eq!(parsed, 0);
    trid
}

fn threads() -> usize {
    std::fs::read_dir("/proc/self/task").map_or(0, Iterator::count)
}

/// The target's process id, where the script's file names a running `nvmf_tgt`.
fn target(dir: &std::path::Path) -> Option<libc::pid_t> {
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
fn plain() -> *mut c_void {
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
    map.map_addr(|at| at.next_multiple_of(MIB2))
}

#[expect(
    clippy::too_many_lines,
    reason = "one process, one start of the env layer"
)]
#[test]
fn nvme_over_rdma_on_a_cabled_pair_through_a_dead_a_hung_and_a_returning_target() {
    let var = |name: &str| std::env::var(name).ok();
    let (Some(peer), Some(own), Some(port), Some(dir)) = (
        var("DEVLIB_PAIR_PEER_ADDR"),
        var("DEVLIB_PAIR_ADDR"),
        var("DEVLIB_FABRICS_PORT"),
        var("DEVLIB_FABRICS_DIR").map(PathBuf::from),
    ) else {
        return absent("no cabled RDMA pair (run tests/fabrics.sh)");
    };
    let watch = Watch::family("spdk");
    let w = observed! { observer: watch.clone() };
    let Some(s) = spdk(&w) else { return };
    let env = start_env(&s, c"devlib-fabrics");
    let before = threads();

    // 4. Failed connects are one null, whatever is wrong: no listener, no such subsystem, an
    // address no machine has (the last within 2 s over RDMA).
    let unused = {
        let (net, _) = peer.rsplit_once('.').expect("an IPv4 address");
        let taken = [peer.clone(), own.clone()];
        (251..254)
            .map(|host| format!("{net}.{host}"))
            .find(|a| !taken.contains(a))
            .expect("three to choose from")
    };
    let here = trid(&s, &peer, &port, NQN);
    let mut waits = Vec::new();
    for wrong in [
        trid(&s, &peer, "1", NQN),
        trid(&s, &peer, &port, "nqn.2016-06.io.spdk:nosuch"),
        trid(&s, &unused, &port, NQN),
    ] {
        let asked = Instant::now();
        // SAFETY: the env layer is started in this process and world.
        let failed = unsafe {
            Controller::new(
                &s,
                &env,
                ControllerSpec {
                    trid: &wrong,
                    opts: None,
                },
            )
        };
        waits.push(asked.elapsed());
        match failed {
            Err(e) => assert_eq!(std::io::Error::from(e).kind(), std::io::ErrorKind::Other),
            // A target that is not there at all makes the second connect fail too; one that
            // answers where none should is a rig this test does not know.
            Ok(_) => panic!("a connect that must fail made a controller"),
        }
    }
    assert!(waits[2] < Duration::from_secs(2), "{waits:?}");
    let asked = Instant::now();
    // SAFETY: as above.
    let ctrlr = match unsafe {
        Controller::new(
            &s,
            &env,
            ControllerSpec {
                trid: &here,
                opts: None,
            },
        )
    } {
        Ok(ctrlr) => ctrlr,
        Err(_) => return absent(&format!("no NVMe-oF target at {peer}:{port}")),
    };
    let connect = asked.elapsed();
    assert!(connect < Duration::from_secs(3), "{connect:?}");
    assert_eq!(
        threads(),
        before,
        "the driver starts no thread for a connection"
    );
    let c = ctrlr.as_ptr();

    // 1. The walk. Identify and geometry.
    // SAFETY: the controller is attached.
    let data = unsafe { s.spdk_nvme_ctrlr_get_data(c) };
    // SAFETY: the driver's copy, good while the controller is attached.
    let data = unsafe { &*data };
    let text = |bytes: &[i8]| {
        bytes
            .iter()
            .map(|b| char::from(b.cast_unsigned()))
            .collect::<String>()
    };
    assert_eq!(
        (text(&{ data.sn }).trim_end(), text(&{ data.mn }).trim_end()),
        ("DEVLIB0001", "devlib fabrics")
    );
    assert!(data.vwc_present());
    // SAFETY: the controller is attached.
    let ns = unsafe { s.spdk_nvme_ctrlr_get_ns(c, 1) };
    assert!(!ns.is_null());
    // SAFETY: the namespace is the attached controller's.
    let sectors = unsafe { s.spdk_nvme_ns_get_num_sectors(ns) };
    // SAFETY: as above.
    let sector = unsafe { s.spdk_nvme_ns_get_sector_size(ns) };
    // SAFETY: as above.
    let most = unsafe { s.spdk_nvme_ns_get_max_io_xfer_size(ns) };
    assert_eq!((sectors, sector, most), (32_768, 512, 131_072));
    let mut qopts = abi::spdk_nvme_io_qpair_opts::default();
    // SAFETY: the controller is attached and `qopts` is valid for a write of its size.
    unsafe {
        s.spdk_nvme_ctrlr_get_default_io_qpair_opts(
            c,
            &raw mut qopts,
            size_of::<abi::spdk_nvme_io_qpair_opts>(),
        )
    };
    qopts.io_queue_size = 8;
    qopts.io_queue_requests = 16;
    let spec = QueuePairSpec {
        controller: &ctrlr,
        opts: Some(&qopts),
    };
    // The commands here bring their own callbacks: the pair lends nothing of its own.
    let unlent = Leases::<u32, 1, Completion>::new();
    // SAFETY: this thread alone uses the pair, and every `Io` below outlives its command.
    let pair = unsafe { QueuePair::polled(&s, spec, unlent) }.expect("a pair");
    let mut rig = Rig {
        s: &s,
        c,
        q: pair.as_ptr(),
        ns,
    };
    assert_eq!(threads(), before);
    let page = DmaSpec {
        len: 4096,
        align: 4096,
        node: None,
    };
    // SAFETY: each buffer is left alone while a command names it. Allocated after the connect.
    let mut out = unsafe { Dma::new(&s, page) }.expect("memory");
    // SAFETY: as above.
    let mut back = unsafe { Dma::new(&s, page) }.expect("memory");
    out.as_mut_slice()[..13].copy_from_slice(b"SPX 4500 call");
    let io = Io::default();
    assert_eq!(
        (rig.write(out.as_mut_ptr(), 0, &io), io.ran.get()),
        (0, 0),
        "none before a poll"
    );
    rig.finish(&io, LIMIT);
    assert!(!io.status.get().is_error());
    let io = Io::default();
    assert_eq!(
        // SAFETY: the rig's handles are live, and `io` outlives the command.
        unsafe { s.spdk_nvme_ns_cmd_flush(ns, rig.q, done, io.arg()) },
        0
    );
    rig.finish(&io, LIMIT);
    assert!(!io.status.get().is_error());
    let io = Io::default();
    assert_eq!(rig.read(back.as_mut_ptr(), 0, &io), 0);
    rig.finish(&io, LIMIT);
    assert_eq!(
        back.as_slice(),
        out.as_slice(),
        "read back what was written"
    );
    let io = Io::default();
    assert_eq!(rig.read(back.as_mut_ptr(), 32_768, &io), 0);
    rig.finish(&io, LIMIT);
    assert_eq!(
        (io.status.get().sct().0, io.ended()),
        (0, (1, sc::LBA_OUT_OF_RANGE.0)),
        "past the end"
    );
    // 16 requests are taken on a queue of 8 entries, and the 17th is told there is no room.
    let ios: Vec<Io> = (0..17).map(|_| Io::default()).collect();
    let taken = ios
        .iter()
        .take_while(|io| rig.read(back.as_mut_ptr(), 0, io) == 0)
        .count();
    assert_eq!(taken, 16);
    assert_eq!(rig.read(back.as_mut_ptr(), 0, &ios[16]), -12, "ENOMEM");
    let until = Instant::now() + LIMIT;
    while ios.iter().map(|io| io.ran.get()).sum::<u32>() < 16 {
        assert!(
            (0..=4).contains(&rig.poll(4)),
            "no poll answers more than it was asked for"
        );
        assert!(Instant::now() < until);
    }
    assert_eq!(ios[16].ran.get(), 0);

    // 3. The memory rule: RDMA refuses a buffer the env layer does not know, with a bare -1.
    let own_memory = plain();
    let io = Io::default();
    assert_eq!(
        (rig.read(own_memory, 0, &io), rig.write(own_memory, 8, &io)),
        (-1, -1)
    );
    // SAFETY: the pair is live and this thread's.
    let outstanding = unsafe { s.spdk_nvme_qpair_get_num_outstanding_reqs(rig.q) };
    assert_eq!((io.ran.get(), outstanding), (0, 0));
    // SAFETY: the range is mapped for the life of the process.
    assert_eq!(unsafe { s.spdk_mem_register(own_memory, MIB2) }, 0);
    assert_eq!(
        rig.read(own_memory, 0, &io),
        0,
        "registered, it is memory a command may name"
    );
    rig.finish(&io, LIMIT);
    assert_eq!(
        // SAFETY: 13 bytes of the mapping, which the completed read wrote.
        unsafe { core::slice::from_raw_parts(own_memory.cast::<u8>(), 13) },
        b"SPX 4500 call"
    );
    // SAFETY: no command names the range.
    assert_eq!(unsafe { s.spdk_mem_unregister(own_memory, MIB2) }, 0);
    let io = Io::default();
    assert_eq!(
        (rig.read(own_memory, 0, &io), io.ran.get()),
        (-1, 0),
        "unregistered, refused again"
    );

    // 6. A timeout of a microsecond is told in a poll, and the command still succeeds.
    // SAFETY: the callback is sound on this thread and takes no argument.
    unsafe { s.spdk_nvme_ctrlr_register_timeout_callback(c, 1, 1, Some(timed_out), null_mut()) };
    let io = Io::default();
    assert_eq!(rig.read(back.as_mut_ptr(), 0, &io), 0);
    rig.finish(&io, LIMIT);
    assert!(IO_TIMEOUTS.load(Ordering::Relaxed) >= 1 && !io.status.get().is_error());
    // SAFETY: a null callback turns it off.
    unsafe { s.spdk_nvme_ctrlr_register_timeout_callback(c, 0, 0, None, null_mut()) };

    // A sanity number: 4,000 reads of 4 KiB, one at a time.
    let mut times: Vec<Duration> = (0..4000)
        .map(|_| {
            let (io, asked) = (Io::default(), Instant::now());
            assert_eq!(rig.read(back.as_mut_ptr(), 0, &io), 0);
            while io.ran.get() == 0 {
                assert!(rig.poll(0) >= 0);
            }
            asked.elapsed()
        })
        .collect();
    times.sort_unstable();
    let median = times[2000];
    assert!(rig.admin() >= 0);

    // 5. Reset with a command out. A reconnect before the pair was polled answers 0 and does
    // nothing; after one poll it reconnects, and the command out is aborted.
    let pre = Io::default();
    assert_eq!(rig.read(back.as_mut_ptr(), 0, &pre), 0);
    assert_eq!(rig.reset(), 0);
    assert_eq!(rig.reconnect(), 0, "not yet noticed, so nothing to do");
    let io = Io::default();
    assert_eq!(rig.read(back.as_mut_ptr(), 0, &io), ENXIO);
    assert_eq!(rig.poll(0), ENXIO, "the pair notices");
    let until = Instant::now() + LIMIT;
    while rig.reconnect() != 0 {
        assert!(Instant::now() < until, "no reconnect within {LIMIT:?}");
    }
    assert_eq!(pre.ended(), (1, sc::ABORTED_SQ_DELETION.0), "aborted, once");
    // SAFETY: the controller is attached; the namespace is asked for again after a reset.
    rig.ns = unsafe { s.spdk_nvme_ctrlr_get_ns(c, 1) };
    let io = Io::default();
    assert_eq!(rig.read(back.as_mut_ptr(), 0, &io), 0);
    rig.finish(&io, LIMIT);
    assert_eq!(&back.as_slice()[..13], b"SPX 4500 call");

    // 10. Discovery: a probe with the discovery NQN asks once for the one subsystem.
    let mut found: Vec<*mut abi::spdk_nvme_ctrlr> = Vec::new();
    let discovery = trid(&s, &peer, &port, DISCOVERY);
    // SAFETY: the callbacks are sound for what the driver gives them, and `found` is valid
    // for them during the call.
    let rc = unsafe {
        s.spdk_nvme_probe(
            &raw const discovery,
            (&raw mut found).cast(),
            Some(probed),
            Some(attached),
            None,
        )
    };
    assert_eq!((rc, PROBED.load(Ordering::Relaxed), found.len()), (0, 1, 1));
    // The subsystem is the one this process is attached to already, so what the probe hands
    // over is the same controller with one more reference, and the detach gives that back.
    assert_eq!(found[0], c);
    // SAFETY: the reference the probe took; the controller stays attached by the first.
    assert_eq!(unsafe { s.spdk_nvme_detach(found[0]) }, 0);

    // 8. A hung target: stopped for 13 s with a command out, then continued. No poll fails;
    // the timeout callback is told of the command, once; the command then succeeds. The card
    // still acknowledges at its own level, so no command is given up on.
    let tgt = target(&dir).expect("the script's target");
    // SAFETY: the callback is sound on this thread and takes no argument.
    unsafe {
        s.spdk_nvme_ctrlr_register_timeout_callback(
            c,
            2_000_000,
            2_000_000,
            Some(timed_out),
            null_mut(),
        )
    };
    let (io_before, hung) = (IO_TIMEOUTS.load(Ordering::Relaxed), Io::default());
    signal(tgt, libc::SIGSTOP);
    assert_eq!(rig.read(back.as_mut_ptr(), 0, &hung), 0);
    let stopped = Instant::now();
    while stopped.elapsed() < Duration::from_secs(13) {
        let polled = (rig.admin(), rig.poll(0));
        assert!(
            polled.0 >= 0 && polled.1 == 0,
            "a hung far end fails no poll: {polled:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(hung.ran.get(), 0);
    signal(tgt, libc::SIGCONT);
    rig.finish(&hung, LIMIT);
    let told = (
        IO_TIMEOUTS.load(Ordering::Relaxed) - io_before,
        ADMIN_TIMEOUTS.load(Ordering::Relaxed),
    );
    // The keep-alive may be told too, when one had been out for its own limit (10 s) by
    // then: it goes out every 5 s, so in a stop of 13 s that depends on where the stop fell.
    // Its count is printed, not asserted.
    assert!(told.0 == 1 && !hung.status.get().is_error(), "{told:?}");
    // SAFETY: a null callback turns it off.
    unsafe { s.spdk_nvme_ctrlr_register_timeout_callback(c, 0, 0, None, null_mut()) };

    // 7. A killed target, with a command out. The admin queue is polled, and it is the admin
    // poll that learns of it; nothing more is submitted to the controller from then on but
    // the one submit that shows the answer.
    let dead = Io::default();
    signal(tgt, libc::SIGSTOP);
    assert_eq!(rig.read(back.as_mut_ptr(), 0, &dead), 0);
    signal(tgt, libc::SIGKILL);
    let killed = Instant::now();
    while rig.admin() != ENXIO {
        assert!(
            killed.elapsed() < Duration::from_secs(1),
            "the admin poll did not notice"
        );
    }
    let noticed = killed.elapsed();
    // SAFETY: the controller is attached.
    assert!(unsafe { s.spdk_nvme_ctrlr_is_failed(c) });
    let io = Io::default();
    assert_eq!(
        (
            rig.poll(0),
            rig.read(back.as_mut_ptr(), 0, &io),
            io.ran.get()
        ),
        (ENXIO, ENXIO, 0)
    );
    assert_eq!(rig.reset(), -1, "it does not come back");
    assert_eq!(dead.ran.get(), 0, "still out");
    drop(pair);
    assert_eq!(
        dead.ended(),
        (1, sc::ABORTED_SQ_DELETION.0),
        "aborted inside the free"
    );

    // 9. A returning target: the script starts another, a reset then succeeds, and a new pair
    // reads. The new target's namespace is new memory.
    std::fs::write(dir.join("again"), b"").expect("the request is written");
    let asked = Instant::now();
    let mut tries = 0;
    loop {
        tries += 1;
        if target(&dir).is_some_and(|new| new != tgt) && rig.reset() == 0 {
            break;
        }
        assert!(
            asked.elapsed() < Duration::from_secs(25),
            "no target came back"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
    let returned = asked.elapsed();
    // SAFETY: the controller is attached.
    assert!(!unsafe { s.spdk_nvme_ctrlr_is_failed(c) });
    let again = Leases::<u32, 1, Completion>::new();
    // SAFETY: this thread alone uses the pair.
    let pair =
        unsafe { QueuePair::polled(&s, spec, again) }.expect("a pair on the returned target");
    // SAFETY: the controller is attached; the namespace is asked for again after a reset.
    let ns = unsafe { s.spdk_nvme_ctrlr_get_ns(c, 1) };
    let rig = Rig {
        s: &s,
        c,
        q: pair.as_ptr(),
        ns,
    };
    let io = Io::default();
    assert_eq!(rig.read(back.as_mut_ptr(), 0, &io), 0);
    rig.finish(&io, LIMIT);
    assert!(!io.status.get().is_error());
    assert!(
        back.as_slice().iter().all(|b| *b == 0),
        "a new target's memory"
    );

    // A pair freed with a command out runs that callback inside the free. 2. Every callback
    // but the three aborts (in the reconnect and in the two frees) ran inside a poll.
    let last = Io::default();
    assert_eq!(rig.read(back.as_mut_ptr(), 0, &last), 0);
    let outside = OUTSIDE.load(Ordering::Relaxed);
    drop(pair);
    assert_eq!(last.ended(), (1, sc::ABORTED_SQ_DELETION.0));
    assert_eq!(
        (outside, OUTSIDE.load(Ordering::Relaxed)),
        (2, 3),
        "outside a poll: the abort in the reconnect, and one in each free"
    );
    ctrlr.detach().expect("detached");
    drop((out, back));
    assert_eq!(threads(), before);
    assert_eq!(watch.refused(), 0);
    eprintln!(
        "fabrics: {own} to {peer}: failed connects after {waits:.1?}, connect {connect:.1?}; median of 4000 reads \
         of 4 KiB {median:.1?}; dead target noticed by the admin poll after {noticed:.1?}; hung 13 s: \
         {} command and {} keep-alive timeouts; target back and reset after {returned:.1?} ({tries} tries)",
        told.0, told.1
    );
}
