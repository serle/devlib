//! The queue pair's owner on the real library, over the loopback interface: a pair polled
//! through its owner, a pair dropped with commands out, a pair freed inside one of its own
//! callbacks, and a second owner of one controller.
//!
//! SPDK's own NVMe-over-TCP target runs as a helper process on 127.0.0.1 and serves memory.
//! The env layer starts once per process, so this file is one test. Where SPDK or its
//! `nvmf_tgt` is absent, the test says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::cell::{Cell, RefCell};
use core::ffi::c_void;
use std::ffi::CString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::target::{self, Target};
use common::{All, Bound, spdk, start_env};
use devlib::lease::{Ended, Leases, Ledger};
use devlib::test_util::{Seen, Watch, absent};
use devlib_spdk::abi::{self, spdk_nvme_generic_command_status_code as sc};
use devlib_spdk::{
    Blocks, Completion, Controller, ControllerSpec, Dma, DmaSpec, QueuePair, QueuePairSpec, Within,
};
use worldports::World;
use worldports_host::{Host, observed};

/// No wait here is longer.
const LIMIT: Duration = Duration::from_secs(10);

/// What the callbacks of one case saw. The callbacks write it through the pointer their
/// commands were given, so each field is a cell.
#[derive(Default)]
struct Case {
    ran: Cell<u32>,
    aborted: Cell<u32>,
    /// The pair `frees_its_pair` frees, and the table it frees it through.
    victim: Cell<Option<(*mut abi::spdk_nvme_qpair, Bound<Host>)>>,
    /// How many callbacks had run when that free returned.
    ran_when_freed: Cell<Option<u32>>,
}

impl Case {
    fn arg(&self) -> *mut c_void {
        core::ptr::from_ref(self).cast_mut().cast()
    }
    /// What a handler does with a completion.
    fn count(&self, cpl: Completion) {
        self.ran.set(self.ran.get() + 1);
        if u32::from(cpl.status().sc()) == sc::ABORTED_SQ_DELETION.0 {
            // SPDK's own abort: over TCP, made after the connection's teardown, which is the
            // word (a command the rows sent themselves is judged by the code alone).
            assert!(
                matches!(cpl.ended(), Ended::Synthesized | Ended::DestroyAcked),
                "{cpl:?}"
            );
            self.aborted.set(self.aborted.get() + 1);
        } else {
            assert_eq!(cpl.ended(), Ended::Device);
        }
    }
}

unsafe extern "C" fn counted(ctx: *mut c_void, cpl: *const abi::spdk_nvme_cpl) {
    // SAFETY: `ctx` is the `Case` the command was submitted with, which outlives it.
    let case = unsafe { &*ctx.cast::<Case>() };
    // SAFETY: the completion is valid during the call.
    let cpl = unsafe { *cpl };
    case.count(Completion {
        cpl,
        ended: cpl.ended(),
    });
}

/// Frees the pair it is a command of, inside that pair's poll, with the library's own call.
unsafe extern "C" fn frees_its_pair(ctx: *mut c_void, cpl: *const abi::spdk_nvme_cpl) {
    // SAFETY: as `counted`'s.
    unsafe { counted(ctx, cpl) };
    // SAFETY: as above.
    let case = unsafe { &*ctx.cast::<Case>() };
    if let Some((pair, lib)) = case.victim.take() {
        // SAFETY: the pair came from the driver and nothing owns it; the other callbacks and
        // the controller are good until the poll that runs this one returns.
        assert_eq!(unsafe { lib.spdk_nvme_ctrlr_free_io_qpair(pair) }, 0);
        case.ran_when_freed.set(Some(case.ran.get()));
    }
}

/// The transport's domain asked in a forked child, while a thread of the parent holds the admin
/// queue again and again (asking the same): `None` before any lock, so the child never waits for
/// a thread it does not have.
fn asks_nothing_in_a_child<W: World>(s: &Bound<W>, ctrlr: &Controller<W>) {
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        let (started, runs) = mpsc::channel();
        let stop = &stop;
        scope.spawn(move || {
            started.send(()).expect("the test waits");
            while !stop.load(Ordering::Relaxed) {
                assert!(ctrlr.rdma_domain(s).is_none(), "TCP offers none");
            }
        });
        runs.recv().expect("the thread runs");
        let mut ended = Vec::new();
        for _ in 0..20 {
            // SAFETY: the child asks the domain (getpid, pidfd_open and statx: no lock) and
            // leaves with `_exit`, running no destructor of the parent's.
            let pid = unsafe { libc::fork() };
            assert!(pid >= 0, "fork");
            if pid == 0 {
                // A hang here is the failure: the alarm ends the child.
                // SAFETY: a plain call.
                unsafe { libc::alarm(2) };
                let some = ctrlr.rdma_domain(s).is_some();
                // SAFETY: the child ends here, without unwinding into the harness.
                unsafe { libc::_exit(i32::from(some)) }
            }
            let mut status = 0;
            // SAFETY: `pid` is this process's child.
            assert_eq!(unsafe { libc::waitpid(pid, &raw mut status, 0) }, pid);
            ended.push(status);
            if status != 0 {
                break;
            }
        }
        stop.store(true, Ordering::Relaxed);
        assert_eq!(ended, [0; 20], "no child waited for the admin queue");
    });
}

#[test]
fn a_pair_is_polled_dropped_and_freed_as_its_owner_says() {
    let watch = Watch::family("spdk");
    let w = observed! { observer: watch.clone() };
    let Some(s) = spdk(&w) else { return };
    let Some(program) = target::program() else {
        return absent("SPDK is installed without its nvmf_tgt program");
    };
    let tgt = Target::start(&program, Path::new(env!("CARGO_TARGET_TMPDIR")), LIMIT);
    let env = start_env(&s, c"devlib-pairs");

    let words = CString::new(format!(
        "trtype:TCP adrfam:IPv4 traddr:127.0.0.1 trsvcid:{} subnqn:{}",
        tgt.port,
        target::NQN
    ))
    .expect("no NUL");
    let mut here = abi::spdk_nvme_transport_id::default();
    // SAFETY: `here` is valid for the write and the words are a C string.
    let parsed = unsafe { s.spdk_nvme_transport_id_parse(&raw mut here, words.as_ptr()) };
    assert_eq!(parsed, 0);
    let spec = ControllerSpec {
        trid: &here,
        opts: None,
    };
    // Records, buffers and lease tables before the controller and the pairs.
    let (polled, dropped, closed, queued, freed) = (
        Case::default(),
        Case::default(),
        Case::default(),
        Case::default(),
        Case::default(),
    );
    let page = DmaSpec {
        len: 4096,
        align: 4096,
        node: None,
    };
    let pool = RefCell::new(
        (0..8)
            // SAFETY: the env layer is started.
            .map(|_| unsafe { Dma::new(&s, page) }.expect("memory"))
            .collect::<Vec<_>>(),
    );
    let take = || pool.borrow_mut().pop().expect("a free buffer");
    // SAFETY: the env layer is started in this process and world.
    let ctrlr = unsafe { Controller::new(&s, &env, spec) }.expect("the target answers");
    let c = ctrlr.as_ptr();
    // SAFETY: the controller is attached.
    let ns = unsafe { s.spdk_nvme_ctrlr_get_ns(c, 1) };
    let pair_of = QueuePairSpec {
        controller: &ctrlr,
        opts: None,
    };
    let at = Blocks {
        ns,
        lba: 0,
        count: 8,
        flags: 0,
    };

    // A second owner for the same place is the same controller, counted: the first still
    // works when the second is detached, and the two share one admin queue.
    // SAFETY: as the first.
    let second = unsafe { Controller::new(&s, &env, spec) }.expect("the same controller again");
    assert_eq!(second.as_ptr(), c, "one controller, two owners");
    second.detach().expect("the count goes down");
    // SAFETY: the controller is still attached: the first owner holds it.
    assert_eq!(unsafe { s.spdk_nvme_ctrlr_get_first_active_ns(c) }, 1);
    asks_nothing_in_a_child(&s, &ctrlr);

    // The driver's own shape: the handler runs inside the poll. Which case it counts for is
    // the test's to say, between calls.
    let case = Cell::new(&polled);
    let mut done = |buf: Dma<_>, cpl: Completion, _: &mut Within<'_, _, _, 8>| {
        case.get().count(cpl);
        pool.borrow_mut().push(buf);
    };
    // SAFETY: this thread alone uses the pair, and only through this value.
    let mut pair = unsafe { QueuePair::new(&s, pair_of, Leases::<Dma<_>, 8, Completion>::new()) }
        .expect("a pair");
    // SAFETY: the namespace is the controller's and the buffer is 8 of its blocks.
    unsafe { pair.read(&s, at, take(), &mut done) }.expect("queued");
    assert_eq!(polled.ran.get(), 0, "queued: the handler waits for a poll");
    let until = Instant::now() + LIMIT;
    let mut got = 0;
    while got == 0 {
        // SAFETY: the pair is this thread's.
        got = unsafe { pair.poll(&s, 0, &mut done) };
        assert!(Instant::now() < until, "no completion within {LIMIT:?}");
    }
    assert_eq!((got, polled.ran.get(), polled.aborted.get()), (1, 1, 0));
    let polls = watch.of("spdk.spdk_nvme_qpair_process_completions");
    assert!(
        polls.entered >= 1 && polls.failed == 0,
        "the owner's poll is the entry's call: {polls:?}"
    );
    watch.refuse_next("spdk.spdk_nvme_qpair_process_completions", "ENXIO");
    // SAFETY: refused, so not made.
    let refused = unsafe { pair.poll(&s, 0, &mut done) };
    assert_eq!(refused, -6, "a refused poll");

    // The admin queue first, then the pair; and after an admin poll below 0, not the pair.
    // SAFETY: as the first read.
    unsafe { pair.read(&s, at, take(), &mut done) }.expect("queued");
    let (admin, own) = (
        "spdk.spdk_nvme_ctrlr_process_admin_completions",
        "spdk.spdk_nvme_qpair_process_completions",
    );
    let before = (watch.of(admin).entered, watch.of(own).entered);
    let until = Instant::now() + LIMIT;
    let mut rounds = 0;
    while polled.ran.get() < 2 {
        // SAFETY: the pair is this thread's; the driver's own admin callbacks are sound to run.
        let got = unsafe { pair.poll_after_admin(&s, 0, &mut done) };
        assert!(got >= 0, "{got}");
        rounds += 1;
        assert!(Instant::now() < until, "no completion within {LIMIT:?}");
    }
    assert_eq!(
        (watch.of(admin).entered, watch.of(own).entered),
        (before.0 + rounds, before.1 + rounds),
        "each round is one admin poll and one poll of the pair"
    );
    let order = watch.order();
    let last_two: Vec<&str> = order[order.len() - 2..]
        .iter()
        .map(|(entry, _)| *entry)
        .collect();
    assert_eq!(last_two, [admin, own], "the admin queue first");
    watch.refuse_next(admin, "ENXIO");
    // SAFETY: the admin poll is refused, so nothing is called.
    let refused = unsafe { pair.poll_after_admin(&s, 0, &mut done) };
    assert_eq!(refused, -6);
    assert_eq!(
        watch.of(own).entered,
        before.1 + rounds,
        "after a failed admin poll the pair is not polled"
    );

    // Dropped with four commands out: the free ends each as aborted, no handler runs, and
    // each buffer is freed and counted abandoned.
    case.set(&dropped);
    for _ in 0..4 {
        // SAFETY: as the first read.
        unsafe { pair.read(&s, at, take(), &mut done) }.expect("queued");
    }
    let frees = watch.of("spdk.spdk_free").entered;
    let ledger = pair.finish();
    assert_eq!(dropped.ran.get(), 0, "a drop has no handler to run");
    assert_eq!(watch.of("spdk.spdk_nvme_ctrlr_free_io_qpair"), Seen::ONCE);
    assert_eq!(
        watch.of("spdk.spdk_free").entered,
        frees + 4,
        "what was lent is freed with the pair"
    );
    assert_eq!((ledger.out, ledger.stray, ledger.undeclared), (0, 0, 0));
    if Ledger::COUNTED {
        assert_eq!(
            (ledger.lent, ledger.returned, ledger.abandoned),
            (6, 2, 4),
            "{ledger:?}"
        );
    }

    // Closed with two commands out: the handler is given both, as aborted for a deleted
    // queue, inside the close.
    case.set(&closed);
    // SAFETY: as the first pair.
    let mut pair = unsafe { QueuePair::new(&s, pair_of, Leases::<Dma<_>, 8, Completion>::new()) }
        .expect("a pair");
    for _ in 0..2 {
        // SAFETY: as the first read.
        unsafe { pair.read(&s, at, take(), &mut done) }.expect("queued");
    }
    let ledger = pair.close(&mut done);
    assert_eq!((closed.ran.get(), closed.aborted.get()), (2, 2));
    assert_eq!((ledger.out, ledger.abandoned), (0, 0), "{ledger:?}");

    // Drained with two commands out, over TCP: no Delete SQ (a fabric's queue is its
    // connection), the free is the word, and the handler is given both, ended by the teardown.
    let drained = Case::default();
    case.set(&drained);
    // SAFETY: as the first pair.
    let mut pair = unsafe { QueuePair::new(&s, pair_of, Leases::<Dma<_>, 8, Completion>::new()) }
        .expect("a pair");
    for _ in 0..2 {
        // SAFETY: as the first read.
        unsafe { pair.read(&s, at, take(), &mut done) }.expect("queued");
    }
    // SAFETY: this thread alone uses the controller and its pairs.
    let end = unsafe { pair.drain(&s, Duration::from_secs(5), &mut done) };
    assert_eq!(
        (end.delete_sq, end.delete_cq, end.reset),
        (None, None, None)
    );
    assert!(end.qid >= 1, "an I/O queue: {}", end.qid);
    assert_eq!(drained.ran.get(), 2, "{end:?}");
    assert_eq!(
        (end.ledger.out, end.ledger.abandoned, end.leaked),
        (0, 0, 0),
        "{end:?}"
    );

    // The same pair as a queue of completions: no code of the test's runs inside the poll.
    // SAFETY: as the first pair.
    let mut pair =
        unsafe { QueuePair::polled(&s, pair_of, Leases::<Dma<_>, 8, Completion>::new()) }
            .expect("a pair");
    // SAFETY: as the first read.
    unsafe { pair.read(&s, at, take()) }.expect("queued");
    let until = Instant::now() + LIMIT;
    let (buf, cpl) = loop {
        // SAFETY: the pair is this thread's.
        let got = unsafe { pair.poll(&s, 0) };
        assert!(got >= 0, "{got}");
        if let Some(ended) = pair.next() {
            break ended;
        }
        assert!(Instant::now() < until, "no completion within {LIMIT:?}");
    };
    queued.count(cpl);
    pool.borrow_mut().push(buf);
    assert_eq!((queued.ran.get(), queued.aborted.get()), (1, 0));
    assert!(pair.next().is_none());
    drop(pair);

    // The rows themselves, for a program that brings its own callbacks: a pair freed inside
    // one of its own callbacks, with three more commands out behind it. The free answers at
    // once and frees nothing; the others run when the poll returns.
    // SAFETY: as the first pair.
    let pair = unsafe { QueuePair::polled(&s, pair_of, Leases::<u32, 8, Completion>::new()) }
        .expect("a pair");
    let q = pair.into_raw().expect("nothing is out");
    let quiet = All::resolve(&Host).expect("the library is bound already");
    let mut buf = take();
    let to = buf.as_mut_ptr();
    let read = |cb: abi::spdk_nvme_cmd_cb| {
        // SAFETY: the namespace is the attached controller's; the buffer is 8 blocks of DMA
        // memory that nothing reads while commands are out; the case outlives the pair.
        let rc = unsafe { s.spdk_nvme_ns_cmd_read(ns, q, to, 0, 8, cb, freed.arg(), 0) };
        assert_eq!(rc, 0);
    };
    read(frees_its_pair);
    for _ in 0..3 {
        read(counted);
    }
    freed.victim.set(Some((q, quiet)));
    let until = Instant::now() + LIMIT;
    while freed.ran_when_freed.get().is_none() {
        // SAFETY: the pair is live until this poll returns, and is not used after it.
        let got = unsafe { s.spdk_nvme_qpair_process_completions(q, 1) };
        assert!(got >= 0, "{got}");
        assert!(Instant::now() < until, "no completion within {LIMIT:?}");
    }
    assert_eq!(
        freed.ran_when_freed.get(),
        Some(1),
        "when the free returned, inside the callback, only that callback had run"
    );
    assert_eq!(
        (freed.ran.get(), freed.aborted.get()),
        (4, 3),
        "when the poll returned, the other three had run, as aborted"
    );

    // Given up raw, the controller comes with a count of the env layer, held until the
    // program's own detach is done.
    let counted = env.counts();
    let (raw, held) = ctrlr.into_raw().expect("the last count");
    assert_eq!(held.counts(), counted, "the env count moved to the caller");
    // SAFETY: the controller is attached, given up, and not used after.
    assert_eq!(unsafe { s.spdk_nvme_detach(raw) }, 0);
    drop(held);
    assert_eq!(watch.of("spdk.spdk_nvme_detach").succeeded, 2);
    drop(buf);
    pool.borrow_mut().clear();
    eprintln!(
        "pairs: 2 of 2 handled inside the owner's polls; a drop with 4 out abandoned 4 and ran \
         no handler; a close with 2 out gave the handler 2 of 2 as aborted; 1 of 1 taken from \
         the polled pair; a free inside a raw callback ran 1 of 4 before it returned and 4 by \
         the end of the poll"
    );
}
