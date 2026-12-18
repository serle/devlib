//! The family's walk on the real library, over the loopback interface: SPDK's own
//! NVMe-over-TCP target runs as a helper process on 127.0.0.1 and serves a namespace backed
//! by memory, and this process attaches to it, reads its geometry, writes, flushes and reads
//! back, fills a queue, resets and reconnects, sees a timeout, and sees the target die.
//!
//! No drive, no card, no huge pages and no privilege: a default test. The env layer starts
//! once per process and pins the calling thread, so this file is one test. Where SPDK or its
//! `nvmf_tgt` is absent, the test says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::cell::RefCell;
use core::ffi::c_void;
use core::ptr::{NonNull, null_mut};
use core::sync::atomic::{AtomicU32, Ordering};
use std::ffi::CString;
use std::path::Path;
use std::time::{Duration, Instant};

use common::target::{self, Target};
use common::{Bound, spdk, start_env};
use devlib::errno::EOPNOTSUPP;
use devlib::lease::{Leases, Ledger, SubmitError};
use devlib::test_util::{Seen, Watch, absent};
use devlib_spdk::abi::{self, spdk_nvme_generic_command_status_code as sc};
use devlib_spdk::codes::ENOTSUP;
use devlib_spdk::{
    AttachError, Blocks, Cmb, Completion, Controller, ControllerSpec, Dma, DmaSpec, QueuePair,
    QueuePairSpec, Within,
};
use devlib_spdk::{MemoryDomain, Tagged, Translate, Translation};
use worldports::World;
use worldports_host::observed;

/// No wait here is longer.
const LIMIT: Duration = Duration::from_secs(10);

static TIMEOUTS: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" fn timed_out(
    _: *mut c_void,
    _: *mut abi::spdk_nvme_ctrlr,
    _: *mut abi::spdk_nvme_qpair,
    _: u16,
) {
    TIMEOUTS.fetch_add(1, Ordering::Relaxed);
}

static PROBED: AtomicU32 = AtomicU32::new(0);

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

/// How often `entry` was entered, refused, made and answered well, and made and failed.
fn counts(watch: &Watch, entry: &str) -> (u32, u32, u32, u32) {
    let seen = watch.of(entry);
    (seen.entered, seen.refused, seen.succeeded, seen.failed)
}

/// Where the target is, as a transport id.
fn trid<W: World>(s: &Bound<W>, port: u16, nqn: &str) -> abi::spdk_nvme_transport_id {
    let words = CString::new(format!(
        "trtype:TCP adrfam:IPv4 traddr:127.0.0.1 trsvcid:{port} subnqn:{nqn}"
    ))
    .expect("no NUL");
    let mut trid = abi::spdk_nvme_transport_id::default();
    assert_eq!(
        // SAFETY: `trid` is valid for the write and the words are a C string.
        unsafe { s.spdk_nvme_transport_id_parse(&raw mut trid, words.as_ptr()) },
        0
    );
    trid
}

fn text(bytes: &[i8]) -> String {
    bytes
        .iter()
        .map(|b| char::from(b.cast_unsigned()))
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// A translator that knows no memory.
struct Nowhere;

// SAFETY: it answers nothing, so the device is given no memory.
unsafe impl Translate for Nowhere {
    fn translate(&self, _: NonNull<u8>, _: usize) -> Option<Translation> {
        None
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one walk, in the order a program makes it"
)]
#[test]
fn a_controller_over_tcp_on_loopback_is_walked_from_connect_to_a_dead_target() {
    let watch = Watch::family("spdk");
    let w = observed! { observer: watch.clone() };
    let Some(s) = spdk(&w) else { return };
    let Some(program) = target::program() else {
        return absent("SPDK is installed without its nvmf_tgt program");
    };
    let mut tgt = Target::start(&program, Path::new(env!("CARGO_TARGET_TMPDIR")), LIMIT);
    let env = start_env(&s, c"devlib-loopback");
    assert!(
        // SAFETY: it reads the env layer's state.
        !unsafe { s.spdk_env_dpdk_external_init() },
        "SPDK started the EAL"
    );

    // Connect. A port nothing listens on, and a name that is no subsystem's, are the same
    // null with no reason; so is a test's refusal, which calls nothing.
    let nowhere = trid(&s, 1, target::NQN);
    let spec = ControllerSpec {
        trid: &nowhere,
        opts: None,
    };
    // SAFETY: the env layer is started in this process and world.
    let failed = unsafe { Controller::new(&s, &env, spec) }.expect_err("nothing listens on port 1");
    assert_eq!(failed.to_string(), "spdk.spdk_nvme_connect failed");
    let AttachError::Refused(why) = &failed else {
        panic!("a fabric's attach is never refused for a shared range: {failed}");
    };
    assert_eq!(why.error().kind(), std::io::ErrorKind::Other);
    assert!(core::ptr::eq(failed.into_spec().trid, &raw const nowhere));
    let unnamed = trid(&s, tgt.port, "nqn.2016-06.io.spdk:nosuch");
    let spec = ControllerSpec {
        trid: &unnamed,
        opts: None,
    };
    assert!(
        // SAFETY: as above.
        unsafe { Controller::new(&s, &env, spec) }.is_err(),
        "no such subsystem"
    );
    let here = trid(&s, tgt.port, target::NQN);
    assert_eq!(here.trtype, abi::spdk_nvme_transport_type::TCP);
    assert_eq!(here.adrfam, abi::spdk_nvmf_adrfam::IPV4);
    let mut opts = abi::spdk_nvme_ctrlr_opts::default();
    let size = size_of::<abi::spdk_nvme_ctrlr_opts>();
    // SAFETY: `opts` is valid for a write of its size.
    unsafe { s.spdk_nvme_ctrlr_get_default_ctrlr_opts(&raw mut opts, size) };
    assert_eq!(
        (
            opts.opts_size,
            opts.keep_alive_timeout_ms,
            opts.transport_retry_count,
            opts.fabrics_connect_timeout_us,
            opts.io_queue_size,
            opts.io_queue_requests,
        ),
        (856, 10_000, 4, 500_000, 256, 512)
    );
    let spec = ControllerSpec {
        trid: &here,
        opts: Some(&opts),
    };
    watch.refuse_next("spdk.spdk_nvme_connect", "FAILED");
    // SAFETY: as above.
    let refused = unsafe { Controller::new(&s, &env, spec) };
    assert!(refused.is_err(), "refused");
    // Discovery, before anything is attached: a probe with the discovery name asks once for
    // the one subsystem, and attaches it. That controller is detached the way that does not
    // wait: begun, then polled.
    let mut found: Vec<*mut abi::spdk_nvme_ctrlr> = Vec::new();
    let discovery = trid(&s, tgt.port, target::DISCOVERY);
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
    let mut detaching = null_mut();
    assert_eq!(
        // SAFETY: the probe attached it, nothing was made on it, and it is not used again.
        unsafe { s.spdk_nvme_detach_async(found[0], &raw mut detaching) },
        0
    );
    assert!(!detaching.is_null());
    let until = Instant::now() + LIMIT;
    let mut again = 0;
    // SAFETY: the context is the one the call above made, and this thread alone polls it; it
    // is freed by the poll that answers 0, and not used after.
    while unsafe { s.spdk_nvme_detach_poll_async(detaching) } != 0 {
        again += 1;
        assert!(Instant::now() < until, "no detach within {LIMIT:?}");
    }
    // "Call again" is an answer: the world was told of no failed undo.
    assert_eq!(
        counts(&watch, "spdk.spdk_nvme_detach_poll_async"),
        (again + 1, 0, again + 1, 0)
    );
    assert_eq!(counts(&watch, "spdk.spdk_nvme_detach_async"), (1, 0, 1, 0));

    // SAFETY: as above; the options came from the library with this size.
    let ctrlr = unsafe { Controller::new(&s, &env, spec) }.expect("the target listens");
    assert_eq!(counts(&watch, "spdk.spdk_nvme_connect"), (4, 1, 1, 2));
    let c = ctrlr.as_ptr();

    // A controller over TCP has no memory buffer: the reservation says so, the map is not
    // asked, and the controller comes back with no count taken.
    let counted = ctrlr.counts();
    let none = Cmb::map(&s, &ctrlr).expect_err("no buffer over TCP");
    assert_eq!(none.error().raw_os_error(), Some(ENOTSUP.get()));
    assert_eq!(counts(&watch, "spdk.spdk_nvme_ctrlr_map_cmb"), (0, 0, 0, 0));
    assert_eq!(ctrlr.counts(), counted);

    // Identify and geometry.
    // SAFETY: the controller is attached.
    let data = unsafe { s.spdk_nvme_ctrlr_get_data(c) };
    // SAFETY: the data is the driver's copy, good while the controller is attached.
    let data = unsafe { &*data };
    assert_eq!(text(&{ data.sn }), target::SERIAL);
    assert_eq!(text(&{ data.mn }), "devlib loopback");
    assert!(data.vwc_present(), "a malloc bdev answers a flush");
    // SAFETY: the controller is attached.
    let first = unsafe { s.spdk_nvme_ctrlr_get_first_active_ns(c) };
    // SAFETY: as above.
    let next = unsafe { s.spdk_nvme_ctrlr_get_next_active_ns(c, first) };
    assert_eq!((first, next), (1, 0));
    // SAFETY: as above.
    let none = unsafe { s.spdk_nvme_ctrlr_get_ns(c, 0) };
    // SAFETY: as above.
    let past = unsafe { s.spdk_nvme_ctrlr_get_ns(c, 99) };
    assert!(
        none.is_null() && past.is_null(),
        "namespace 0, and one past the last"
    );
    // SAFETY: as above.
    let ns = unsafe { s.spdk_nvme_ctrlr_get_ns(c, 1) };
    assert!(!ns.is_null());
    // SAFETY: the namespace is the attached controller's, not reset since.
    let id = unsafe { s.spdk_nvme_ns_get_id(ns) };
    // SAFETY: as above.
    let sector = unsafe { s.spdk_nvme_ns_get_sector_size(ns) };
    // SAFETY: as above.
    let sectors = unsafe { s.spdk_nvme_ns_get_num_sectors(ns) };
    // SAFETY: as above.
    let most = unsafe { s.spdk_nvme_ns_get_max_io_xfer_size(ns) };
    // SAFETY: as above.
    let flags = abi::spdk_nvme_ns_flags(unsafe { s.spdk_nvme_ns_get_flags(ns) });
    // SAFETY: as above.
    let ns_data = unsafe { s.spdk_nvme_ns_get_data(ns) };
    // SAFETY: the data is the driver's copy, good as long as the namespace is.
    let ns_data = unsafe { &*ns_data };
    assert_eq!(
        (id, sector, sectors, most),
        (1, 512, target::BLOCKS, 131_072)
    );
    assert!(
        flags.contains(abi::spdk_nvme_ns_flags::FLUSH_SUPPORTED),
        "{flags:?}"
    );
    assert_eq!(
        (ns_data.nsze, ns_data.block_size()),
        (target::BLOCKS, Some(512))
    );

    // A pair of 16 requests.
    let mut qopts = abi::spdk_nvme_io_qpair_opts::default();
    let size = size_of::<abi::spdk_nvme_io_qpair_opts>();
    // SAFETY: the controller is attached and `qopts` is valid for a write of its size.
    unsafe { s.spdk_nvme_ctrlr_get_default_io_qpair_opts(c, &raw mut qopts, size) };
    assert_eq!((qopts.opts_size, qopts.io_queue_requests), (80, 512));
    qopts.io_queue_size = 8;
    qopts.io_queue_requests = 16;
    let spec = QueuePairSpec {
        controller: &ctrlr,
        opts: Some(&qopts),
    };
    // What is lent lives in the table, made before the pair: a buffer and the test's own
    // number for its command. 32 slots, so that the driver's 16 requests run out first.
    let page = DmaSpec {
        len: 4096,
        align: 4096,
        node: None,
    };
    const BUFFERS: usize = 18;
    // Buffers not lent wait here; a completion puts its buffer back.
    let pool = RefCell::new(
        (0..BUFFERS)
            // SAFETY: the env layer is started.
            .map(|_| unsafe { Dma::new(&s, page) }.expect("memory"))
            .collect::<Vec<_>>(),
    );
    // How each command ended, by its number, in the order the handler was told.
    let ends: RefCell<Vec<(usize, abi::spdk_nvme_status)>> = RefCell::new(Vec::new());
    let mut done = |Tagged { part: buf, tag }: Tagged<Dma<_>, usize>,
                    cpl: Completion,
                    _: &mut Within<'_, _, _, 32>| {
        ends.borrow_mut().push((tag, cpl.status()));
        pool.borrow_mut().push(buf);
    };
    let take = || pool.borrow_mut().pop().expect("a free buffer");
    let ended = |tag: usize| ends.borrow().iter().filter(|(t, _)| *t == tag).count();
    let status = |tag: usize| {
        let all = ends.borrow();
        all.iter().find(|(t, _)| *t == tag).expect("ended").1
    };
    let at = |lba| Blocks {
        ns,
        lba,
        count: 8,
        flags: 0,
    };
    watch.refuse_next("spdk.spdk_nvme_ctrlr_alloc_io_qpair", "FAILED");
    // SAFETY: refused, so not made.
    let refused = match unsafe {
        QueuePair::new(
            &s,
            spec,
            Leases::<Tagged<Dma<_>, usize>, 32, Completion>::new(),
        )
    } {
        Ok(pair) => panic!("refused, and made: {:?}", pair.close(&mut done)),
        Err(refused) => refused,
    };
    assert_eq!(
        refused.to_string(),
        "spdk.spdk_nvme_ctrlr_alloc_io_qpair failed"
    );
    // SAFETY: this thread alone uses the pair, and only through this value.
    let mut pair = unsafe {
        QueuePair::new(
            &s,
            spec,
            Leases::<Tagged<Dma<_>, usize>, 32, Completion>::new(),
        )
    }
    .expect("a pair");
    let q = pair.as_ptr();
    // Polls the pair until command `$tag` has ended: how many polls it took.
    macro_rules! finish {
        ($tag:expr) => {{
            let until = Instant::now() + LIMIT;
            let mut polls = 0;
            while ended($tag) == 0 {
                // SAFETY: the pair is live and this thread's.
                let got = unsafe { pair.poll(&s, 0, &mut done) };
                assert!(got >= 0, "the pair failed: {got}");
                polls += 1;
                assert!(Instant::now() < until, "no completion within {LIMIT:?}");
            }
            polls
        }};
    }
    // SAFETY: the pair is live and this thread's.
    assert_eq!(unsafe { pair.poll(&s, 0, &mut done) }, 0, "idle");

    // Write, flush, read back.
    let mut out = take();
    assert!(out.as_slice().iter().all(|b| *b == 0), "zeroed");
    out.as_mut_slice()[..13].copy_from_slice(b"SPX 4500 call");
    // SAFETY: the namespace is the controller's and the buffer is 8 of its blocks.
    unsafe { pair.write(&s, at(0), Tagged { part: out, tag: 1 }, &mut done) }.expect("queued");
    assert_eq!(
        (ended(1), pair.outstanding(), pool.borrow().len()),
        (0, 1, BUFFERS - 1),
        "queued: the handler waits for a poll, and the buffer is the device's"
    );
    let write_polls: u32 = finish!(1);
    assert!(!status(1).is_error());
    // SAFETY: the namespace is the controller's.
    unsafe {
        pair.flush(
            &s,
            ns,
            Tagged {
                part: take(),
                tag: 2,
            },
            &mut done,
        )
    }
    .expect("queued");
    finish!(2);
    assert!(!status(2).is_error());
    // SAFETY: as the write.
    unsafe {
        pair.read(
            &s,
            at(0),
            Tagged {
                part: take(),
                tag: 3,
            },
            &mut done,
        )
    }
    .expect("queued");
    finish!(3);
    assert!(!status(3).is_error());
    {
        let back = take();
        assert_eq!(&back.as_slice()[..13], b"SPX 4500 call");
        assert!(back.as_slice()[13..].iter().all(|b| *b == 0));
        pool.borrow_mut().push(back);
    }
    // TCP offers no RDMA memory domain: a read through a domain is refused before any call.
    // The controller keeps its transport's answer for the reset generation, so the pair's
    // submits ask the transport nothing more.
    assert!(ctrlr.rdma_domain(&s).is_none());
    let asked = watch.of("spdk.spdk_nvme_ctrlr_get_memory_domains").entered;
    let stand_in = Box::new(0_u64);
    // SAFETY: nothing reads the protection domain: no I/O goes through this domain, whose
    // last count is dropped below.
    let domain = unsafe {
        MemoryDomain::new(
            &s,
            (&raw const *stand_in).cast_mut().cast(),
            c"devlib-loopback",
            Nowhere,
        )
    }
    .expect("a domain");
    for tag in [5, 6] {
        // SAFETY: refused before any call.
        let refused =
            unsafe { pair.read_in(&s, at(0), &domain, Tagged { part: take(), tag }, &mut done) }
                .expect_err("no RDMA domain over TCP");
        let SubmitError::Refused { code, lent } = refused else {
            panic!("refused with a code: {refused}");
        };
        assert_eq!(code, -EOPNOTSUPP.get());
        pool.borrow_mut().push(lent.part);
    }
    assert_eq!(watch.of("spdk.spdk_nvme_ns_cmd_read_ext").entered, 0);
    assert_eq!(
        watch.of("spdk.spdk_nvme_ctrlr_get_memory_domains").entered,
        asked,
        "the controller's answer is kept"
    );
    drop(domain);
    // A read past the end is the drive's refusal, in the completion.
    // SAFETY: as the write.
    unsafe {
        pair.read(
            &s,
            at(target::BLOCKS),
            Tagged {
                part: take(),
                tag: 4,
            },
            &mut done,
        )
    }
    .expect("queued");
    finish!(4);
    assert_eq!(
        (
            status(4).is_error(),
            u32::from(status(4).sc()),
            status(4).sct()
        ),
        (
            true,
            sc::LBA_OUT_OF_RANGE.0,
            abi::spdk_nvme_status_code_type::GENERIC
        )
    );

    // A full queue: 16 requests are taken, and the 17th is told there is no room and handed
    // its buffer back.
    let mut taken = 0;
    let full = loop {
        // SAFETY: as the write.
        match unsafe {
            pair.read(
                &s,
                at(0),
                Tagged {
                    part: take(),
                    tag: 100 + taken,
                },
                &mut done,
            )
        } {
            Ok(()) => taken += 1,
            Err(SubmitError::Refused { code, lent }) => {
                assert_eq!(lent.tag, 100 + taken, "the buffer that was refused");
                pool.borrow_mut().push(lent.part);
                break code;
            }
            Err(other) => panic!("{other:?}"),
        }
    };
    assert_eq!((taken, full), (16, -devlib_spdk::codes::ENOMEM.get()));
    // SAFETY: the pair is live and this thread's.
    assert_eq!(unsafe { s.spdk_nvme_qpair_get_num_outstanding_reqs(q) }, 16);
    assert_eq!(pair.outstanding(), 16);
    assert_eq!(ends.borrow().len(), 4, "no handler before a poll");
    // A refused poll answers the failure and runs no handler: the commands stay out.
    watch.refuse_next("spdk.spdk_nvme_qpair_process_completions", "ENXIO");
    // SAFETY: refused, so not made.
    assert_eq!(unsafe { pair.poll(&s, 0, &mut done) }, -6);
    assert_eq!(ends.borrow().len(), 4);
    let until = Instant::now() + LIMIT;
    let mut most_in_a_poll = 0;
    while ends.borrow().len() < 20 {
        // SAFETY: the pair is live and this thread's.
        let got = unsafe { pair.poll(&s, 4, &mut done) };
        assert!((0..=4).contains(&got), "{got}");
        most_in_a_poll = most_in_a_poll.max(got);
        assert!(Instant::now() < until);
    }
    assert!((100..116).all(|tag| ended(tag) == 1 && !status(tag).is_error()));
    assert_eq!(ended(116), 0, "the one that was not taken never ended");
    assert_eq!((pair.outstanding(), pool.borrow().len()), (0, BUFFERS));
    // A refused submit answers its code, hands the buffer back, and no handler runs.
    watch.refuse_next("spdk.spdk_nvme_ns_cmd_read", "ENOMEM");
    // SAFETY: refused, so not made.
    match unsafe {
        pair.read(
            &s,
            at(0),
            Tagged {
                part: take(),
                tag: 5,
            },
            &mut done,
        )
    } {
        Err(SubmitError::Refused { code: -12, lent }) => pool.borrow_mut().push(lent.part),
        other => panic!("{other:?}"),
    }
    assert_eq!(ended(5), 0);
    // SAFETY: the controller is attached, and this thread polls its admin queue.
    assert_eq!(unsafe { s.spdk_nvme_ctrlr_process_admin_completions(c) }, 0);

    // A timeout of a microsecond: the callback is told, and the command still completes.
    // SAFETY: the callback is sound on this thread and takes no argument.
    unsafe { s.spdk_nvme_ctrlr_register_timeout_callback(c, 1, 1, Some(timed_out), null_mut()) };
    // SAFETY: as the write.
    unsafe {
        pair.read(
            &s,
            at(0),
            Tagged {
                part: take(),
                tag: 6,
            },
            &mut done,
        )
    }
    .expect("queued");
    finish!(6);
    let timeouts = TIMEOUTS.load(Ordering::Relaxed);
    assert!(timeouts >= 1 && !status(6).is_error(), "{timeouts}");
    // SAFETY: a null callback turns it off.
    unsafe { s.spdk_nvme_ctrlr_register_timeout_callback(c, 0, 0, None, null_mut()) };

    // Reset with a command out, then: poll the pair once, reconnect it, ask for the
    // namespace again. The reset is a call on the controller that may end the pair's
    // commands, so it is made as a dispatch point of the pair.
    // SAFETY: as the write.
    unsafe {
        pair.read(
            &s,
            at(0),
            Tagged {
                part: take(),
                tag: 7,
            },
            &mut done,
        )
    }
    .expect("queued");
    // SAFETY: no other thread uses the controller or its pair.
    let reset = || unsafe { s.spdk_nvme_ctrlr_reset(c) };
    // SAFETY: the controller is attached, and this thread polls its admin queue.
    let admin = || unsafe { s.spdk_nvme_ctrlr_process_admin_completions(c) };
    watch.refuse_next("spdk.spdk_nvme_ctrlr_reset", "FAILED");
    assert_eq!(pair.during(&mut done, reset), -1);
    assert_eq!(pair.during(&mut done, reset), 0);
    // SAFETY: the pair is live.
    let reason = unsafe { s.spdk_nvme_qpair_get_failure_reason(q) };
    assert_eq!(reason, abi::spdk_nvme_qp_failure_reason::LOCAL);
    // SAFETY: the pair is live and this thread's.
    let noticed = unsafe { pair.poll(&s, 0, &mut done) };
    assert_eq!(noticed, -6, "the pair notices");
    let until = Instant::now() + LIMIT;
    let mut tries = 0;
    loop {
        tries += 1;
        // SAFETY: the pair is live and this thread's.
        match unsafe { pair.reconnect(&s, &mut done) } {
            0 => break,
            again => assert_eq!(again, -devlib_spdk::codes::EAGAIN.get()),
        }
        assert!(Instant::now() < until, "no reconnect within {LIMIT:?}");
    }
    assert_eq!(
        (ended(7), u32::from(status(7).sc())),
        (1, sc::ABORTED_SQ_DELETION.0),
        "the command out at the reset was aborted, once"
    );
    // SAFETY: the controller is attached.
    let ns = unsafe { s.spdk_nvme_ctrlr_get_ns(c, 1) };
    let at = |lba| Blocks {
        ns,
        lba,
        count: 8,
        flags: 0,
    };
    // The buffers come back in the order their commands ended: zero the next, so that what
    // it holds afterwards is what this read put there.
    let mut fresh = take();
    fresh.as_mut_slice().fill(0);
    // SAFETY: as the write, on the namespace asked for after the reset.
    unsafe {
        pair.read(
            &s,
            at(0),
            Tagged {
                part: fresh,
                tag: 8,
            },
            &mut done,
        )
    }
    .expect("queued");
    finish!(8);
    {
        let back = take();
        assert_eq!(
            &back.as_slice()[..13],
            b"SPX 4500 call",
            "the namespace kept its bytes"
        );
        pool.borrow_mut().push(back);
    }

    // The target dies with a command out. Over TCP the pair's own poll notices.
    // SAFETY: the target is this test's own child; stopped first, so that the command is
    // certainly out when it dies.
    assert_eq!(unsafe { libc::kill(tgt.pid(), libc::SIGSTOP) }, 0);
    // SAFETY: as the write.
    unsafe {
        pair.read(
            &s,
            at(0),
            Tagged {
                part: take(),
                tag: 9,
            },
            &mut done,
        )
    }
    .expect("queued");
    let killed = Instant::now();
    tgt.kill();
    assert!(tgt.exited());
    let until = Instant::now() + LIMIT;
    let noticed = loop {
        // SAFETY: the pair is live and this thread's.
        let got = unsafe { pair.poll(&s, 0, &mut done) };
        if got != 0 {
            break got;
        }
        assert!(Instant::now() < until, "the dead target was not noticed");
    };
    let after = killed.elapsed();
    assert_eq!(noticed, -6);
    assert_eq!(
        (ended(9), u32::from(status(9).sc())),
        (1, sc::ABORTED_SQ_DELETION.0),
        "the command out was aborted inside the failing poll"
    );
    // SAFETY: as the write; the pair has failed, so nothing is queued.
    match unsafe {
        pair.read(
            &s,
            at(0),
            Tagged {
                part: take(),
                tag: 10,
            },
            &mut done,
        )
    } {
        Err(SubmitError::Refused { code: -6, lent }) => pool.borrow_mut().push(lent.part),
        other => panic!("a failed pair takes no command: {other:?}"),
    }
    assert_eq!(ended(10), 0);
    let until = Instant::now() + LIMIT;
    while pair.during(&mut done, admin) != -6 {
        assert!(Instant::now() < until, "the admin queue did not notice");
    }
    assert_eq!(pair.during(&mut done, reset), -1, "it does not come back");
    // SAFETY: the controller is attached.
    assert!(unsafe { s.spdk_nvme_ctrlr_is_failed(c) });
    // SAFETY: the pair is live and this thread's.
    assert_eq!(unsafe { pair.reconnect(&s, &mut done) }, -6);

    // The end: the pair, then the controller, then the memory. Every lease is accounted for.
    let ledger = pair.close(&mut done);
    assert_eq!(
        (
            ledger.out,
            ledger.abandoned,
            ledger.stray,
            ledger.undeclared,
            ledger.refused_drops
        ),
        (0, 0, 0, 0, 0),
        "{ledger:?}"
    );
    if Ledger::COUNTED {
        assert_eq!(
            (ledger.lent, ledger.returned, ledger.refused_back),
            (27, 24, 3)
        );
    }
    assert_eq!(watch.of("spdk.spdk_nvme_ctrlr_free_io_qpair"), Seen::ONCE);
    ctrlr
        .detach()
        .expect("a detach with the far end gone still ends");
    assert_eq!(watch.of("spdk.spdk_nvme_detach"), Seen::ONCE);
    assert_eq!(watch.of("spdk.spdk_free"), Seen::default());
    assert_eq!(pool.borrow().len(), BUFFERS, "every buffer came back");
    pool.borrow_mut().clear();
    assert_eq!(counts(&watch, "spdk.spdk_free"), (18, 0, 18, 0));
    assert_eq!(
        counts(&watch, "spdk.spdk_nvme_ctrlr_alloc_io_qpair"),
        (2, 1, 1, 0)
    );
    assert_eq!(counts(&watch, "spdk.spdk_nvme_ctrlr_reset"), (3, 1, 1, 1));
    assert_eq!(watch.refused(), 5, "connect, pair, poll, read, reset");
    eprintln!(
        "loopback: write done after {write_polls} polls; 16 of 17 reads taken, at most \
         {most_in_a_poll} completions a poll; {timeouts} timeout callbacks; reconnect after \
         {tries} calls; dead target noticed by the pair's poll after {after:?}"
    );
}
