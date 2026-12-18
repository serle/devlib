//! The family on a real NVMe drive, through SPDK's own driver for the PCI bus: the drive
//! attached by its PCI address, what it says of itself beside what the kernel said before it
//! let go, patterns written and read back at both ends of each range the test was given, a
//! flush, a write that asks for flash at once, a full queue, memory of the program's own, a
//! timeout, a reset, a timed burst, and the drain: a pair ended at the controller's word (raw
//! Delete SQ and Delete CQ), its queue identifier given to the next pair, and a reset through
//! the counted controller while that pair has reads out, which end `Reset`.
//!
//! Behind `test_hw`: **it writes to a drive.** Through SPDK a drive has no partitions, so the
//! test keeps to the block ranges it was given, and to nothing else:
//!
//! - every write is submitted by one function, [`Rig::write`], which takes a
//!   [`Span`](common::range::Span): blocks that a [`Range`] has already found to be its own;
//! - before anything is attached the test asks each range for blocks it does not have, and
//!   is refused;
//! - at the end it checks every write it made, and every write the world was told of,
//!   against the ranges once more, and prints them.
//!
//! It sends reads, writes and flushes, and asks the controller for nothing but what the
//! driver itself asks while it attaches, and the drain's Delete SQ and Delete CQ of its own
//! queues: no format, no change to a namespace, a feature or the
//! firmware. It changes no driver binding and no huge-page setting: `tests/drive.sh` has the
//! machine's own rig hand the drive over before and take it back after, and tells this test:
//!
//! | Variable | What it holds |
//! |---|---|
//! | `DEVLIB_DRIVE_RANGES` | the range files, separated by `:`; the first is where the one-range cases write |
//! | `DEVLIB_DRIVE_MODEL`, `DEVLIB_DRIVE_SERIAL`, `DEVLIB_DRIVE_BYTES` | what the kernel said of the drive while it still had it |
//!
//! A range file is lines of `key: value`: `label`, `serial`, `pci`, `nsid`, `lba_size`,
//! `start_lba`, `lba_count`.
//!
//! The env layer starts once per process, so this file is one test. Without the variables, or
//! without a free huge page, it says so and passes.

#![cfg(feature = "test_hw")]

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;
#[path = "drive/rig.rs"]
mod rig;

use core::cell::RefCell;
use core::ffi::{c_int, c_void};
use core::ptr::null_mut;
use core::sync::atomic::Ordering;
use std::ffi::CString;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Barrier;
use std::thread;
use std::time::{Duration, Instant};

use common::{All, spdk};
use devlib::lease::Ended;
use devlib::lease::Leases;
use devlib::test_util::{Watch, absent};
use devlib_spdk::abi::{self, spdk_nvme_generic_command_status_code as sc};
use devlib_spdk::codes::ENOTSUP;
use devlib_spdk::{
    Answered, Blocks, Cmb, Completion, Controller, ControllerSpec, Dma, DmaSpec, QueuePair,
    QueuePairSpec, Within,
};
use rig::{
    BYTES, ENOMEM, Io, LIMIT, MIB2, PLACES, Rig, TIMEOUTS, Tally, done, free_huge_pages, pattern,
    plain, ranges, refuses_what_is_outside, start_env_on, tallied, text, timed_out,
};
use worldports_host::{Host, observed};

/// Blocks of a namespace, for reads on several threads.
#[derive(Clone, Copy)]
struct Across(Blocks);

// SAFETY: the namespace is the driver's, which serves it to every thread of the controller;
// the pointer is only passed back to the driver.
unsafe impl Send for Across {}
// SAFETY: as above.
unsafe impl Sync for Across {}

impl Across {
    fn blocks(self) -> Blocks {
        self.0
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one process, one start of the env layer"
)]
#[test]
fn a_real_drive_is_attached_written_inside_its_ranges_timed_and_given_back() {
    let var = |name: &str| std::env::var(name).ok();
    let (Some(files), Some(model), Some(serial), Some(bytes)) = (
        var("DEVLIB_DRIVE_RANGES"),
        var("DEVLIB_DRIVE_MODEL"),
        var("DEVLIB_DRIVE_SERIAL"),
        var("DEVLIB_DRIVE_BYTES").and_then(|bytes| bytes.parse::<u64>().ok()),
    ) else {
        return absent("no drive was handed over (run tests/drive.sh)");
    };
    if free_huge_pages() == 0 {
        return absent("no free huge page: a drive on the PCI bus needs memory that stays put");
    }
    let ranges = ranges(&files, &serial);
    ranges.iter().for_each(refuses_what_is_outside);
    let primary = &ranges[0];
    let block = primary.lba_size as usize;
    let blocks = u32::try_from(BYTES / block).expect("a few");
    assert!(
        primary.count() >= PLACES * u64::from(blocks) + 64,
        "the first range holds the burst"
    );

    let watch = Watch::family("spdk");
    let w = observed! { observer: watch.clone() };
    let Some(s) = spdk(&w) else { return };
    let at = CString::new(primary.pci.as_str()).expect("no NUL");
    let mut pci = abi::spdk_pci_addr::default();
    // SAFETY: `pci` is valid for the write and the address is a C string.
    let parsed = unsafe { s.spdk_pci_addr_parse(&raw mut pci, at.as_ptr()) };
    assert_eq!(parsed, 0, "a PCI address: {}", primary.pci);
    let env = start_env_on(&s, &mut pci);

    // Attach, by the PCI address the ranges name.
    let words = CString::new(format!("trtype:PCIe traddr:{}", primary.pci)).expect("no NUL");
    let mut trid = abi::spdk_nvme_transport_id::default();
    // SAFETY: `trid` is valid for the write and the words are a C string.
    let parsed = unsafe { s.spdk_nvme_transport_id_parse(&raw mut trid, words.as_ptr()) };
    assert_eq!(parsed, 0);
    assert_eq!(trid.trtype, abi::spdk_nvme_transport_type::PCIE);
    let attaching = Instant::now();
    let spec = ControllerSpec {
        trid: &trid,
        opts: None,
    };
    // SAFETY: the env layer is started in this process and world.
    let ctrlr = unsafe { Controller::new(&s, &env, spec) }.expect("the drive attaches");
    let attached = attaching.elapsed();
    let c = ctrlr.as_ptr();

    // What the drive says of itself, beside what the kernel said. Nothing is written before
    // the serial number is the one the ranges were made for.
    // SAFETY: the controller is attached.
    let data = unsafe { s.spdk_nvme_ctrlr_get_data(c) };
    // SAFETY: the data is the driver's copy, good while the controller is attached.
    let data = unsafe { &*data };
    assert_eq!(
        (text(&{ data.sn }), text(&{ data.mn })),
        (serial.clone(), model.clone()),
        "the drive the kernel described"
    );

    // The controller memory buffer: mapped, written and unmapped where the drive has one, or
    // refused `ENOTSUP` before any map where it has none. Either way no count is kept.
    let counted = ctrlr.counts();
    let cmb = match Cmb::map(&s, &ctrlr) {
        Ok(cmb) => {
            assert!(!cmb.is_empty(), "a mapped buffer has bytes");
            // SAFETY: the first byte is the mapping's, and no command names it.
            unsafe { cmb.as_ptr().write_volatile(0x5a) };
            let len = cmb.len();
            cmb.unmap().expect("nothing else holds the mapping");
            format!("a buffer of {len} bytes, mapped, stored to and unmapped")
        }
        Err(e) => {
            assert_eq!(e.error().raw_os_error(), Some(ENOTSUP.get()), "{e:?}");
            "none (ENOTSUP)".to_owned()
        }
    };
    assert_eq!(ctrlr.counts(), counted);
    eprintln!("drive: controller memory buffer: {cmb}");
    let cache = data.vwc_present();
    // SAFETY: the controller is attached.
    let first = unsafe { s.spdk_nvme_ctrlr_get_first_active_ns(c) };
    // SAFETY: as above.
    let next = unsafe { s.spdk_nvme_ctrlr_get_next_active_ns(c, first) };
    assert_eq!(
        (first, next),
        (primary.nsid, 0),
        "one namespace, the ranges'"
    );
    // SAFETY: as above.
    let ns = unsafe { s.spdk_nvme_ctrlr_get_ns(c, first) };
    assert!(!ns.is_null());
    // SAFETY: the namespace is the attached controller's, not reset since.
    let sector = unsafe { s.spdk_nvme_ns_get_sector_size(ns) };
    // SAFETY: as above.
    let sectors = unsafe { s.spdk_nvme_ns_get_num_sectors(ns) };
    // SAFETY: as above.
    let most = unsafe { s.spdk_nvme_ns_get_max_io_xfer_size(ns) };
    // SAFETY: as above.
    let flags = abi::spdk_nvme_ns_flags(unsafe { s.spdk_nvme_ns_get_flags(ns) });
    assert_eq!(
        (sector, sectors * u64::from(sector)),
        (primary.lba_size, bytes),
        "the block size of the ranges, and the size the kernel gave"
    );
    assert!(
        ranges.iter().all(|range| range.end() <= sectors),
        "every range ends inside the namespace"
    );
    assert!(
        flags.contains(abi::spdk_nvme_ns_flags::FLUSH_SUPPORTED),
        "{flags:?}"
    );

    let written = RefCell::new(Vec::new());
    // The commands here bring their own callbacks: the pair lends nothing of its own.
    let own = Leases::<u32, 1, Completion>::new();
    // SAFETY: this thread alone uses the pair, and every command's state outlives it.
    let pair = unsafe {
        QueuePair::polled(
            &s,
            QueuePairSpec {
                controller: &ctrlr,
                opts: None,
            },
            own,
        )
    }
    .expect("a pair");
    let rig = Rig {
        s: &s,
        q: pair.as_ptr(),
        ns,
        written: &written,
    };
    let page = DmaSpec {
        len: BYTES,
        align: 4096,
        node: None,
    };
    // SAFETY: the env layer is started; each buffer is left alone while a command names it.
    let mut out = unsafe { Dma::new(&s, page) }.expect("memory");
    // SAFETY: as above.
    let mut back = unsafe { Dma::new(&s, page) }.expect("memory");
    let mut size = BYTES as u64;
    // SAFETY: the buffer is the env layer's, and `size` is valid for the write.
    let physical = unsafe { s.spdk_vtophys(out.as_mut_ptr().cast_const(), &raw mut size) };
    assert_ne!(
        physical,
        abi::SPDK_VTOPHYS_ERROR,
        "the env layer knows an address the drive may be given for its own memory"
    );

    // The blocks next to the ranges, which are not this test's: read now, and again at the
    // end.
    let beside: Vec<u64> = ranges
        .iter()
        .flat_map(|range| [range.start().checked_sub(8), Some(range.end())])
        .flatten()
        .filter(|lba| lba + 8 <= sectors && !ranges.iter().any(|range| range.holds(*lba, 1)))
        .collect();
    let neighbours = |rig: &Rig<'_, _>, to: &mut Dma<_>| -> Vec<Vec<u8>> {
        beside
            .iter()
            .map(|lba| {
                let io = Io::default();
                assert_eq!(rig.read(*lba, blocks, to.as_mut_ptr(), done, io.arg()), 0);
                rig.finish(&io);
                assert_eq!(io.ended(), (0, 0), "the blocks at {lba} are read");
                to.as_slice().to_vec()
            })
            .collect()
    };
    let before = neighbours(&rig, &mut back);

    // Both ends of each range: a pattern, a flush, read back; then another pattern written
    // with force unit access, and read back with no flush between.
    let mut took: [Vec<Duration>; 2] = [Vec::new(), Vec::new()];
    for range in &ranges {
        for span in [
            range.span(0, blocks).expect("inside"),
            range.last(blocks).expect("inside"),
        ] {
            for (pass, how) in [(1, 0), (2, abi::SPDK_NVME_IO_FLAGS_FORCE_UNIT_ACCESS)] {
                pattern(out.as_mut_slice(), span, block, pass);
                let io = Io::default();
                assert_eq!(rig.write(span, out.as_mut_ptr(), how, done, io.arg()), 0);
                assert_eq!(io.ran.get(), 0, "queued: the callback waits for a poll");
                let asked = Instant::now();
                rig.finish(&io);
                took[usize::from(how != 0)].push(asked.elapsed());
                assert_eq!(io.ended(), (0, 0), "the write at {}", span.lba());
                if how == 0 {
                    let io = Io::default();
                    assert_eq!(rig.flush(&io), 0);
                    rig.finish(&io);
                    assert_eq!(io.ended(), (0, 0), "the flush");
                }
                back.as_mut_slice().fill(0xee);
                let io = Io::default();
                assert_eq!(
                    rig.read(span.lba(), blocks, back.as_mut_ptr(), done, io.arg()),
                    0
                );
                rig.finish(&io);
                assert_eq!(io.ended(), (0, 0), "the read at {}", span.lba());
                assert!(
                    back.as_slice() == out.as_slice(),
                    "pass {pass} at {} of `{}` reads back as written",
                    span.lba(),
                    range.label
                );
            }
        }
    }

    // More timed writes of each kind, on the first blocks of the first range, each with
    // contents of its own: with the patterns' above, 4 a range and 32 here of each kind.
    let span = ranges[0].span(0, blocks).expect("inside");
    for sample in 0..32 {
        for (kind, how) in [(0, 0), (1, abi::SPDK_NVME_IO_FLAGS_FORCE_UNIT_ACCESS)] {
            pattern(out.as_mut_slice(), span, block, 3 + 2 * sample + kind);
            let io = Io::default();
            assert_eq!(rig.write(span, out.as_mut_ptr(), how, done, io.arg()), 0);
            let asked = Instant::now();
            rig.finish(&io);
            took[usize::from(how != 0)].push(asked.elapsed());
            assert_eq!(io.ended(), (0, 0), "timed write {sample} at {}", span.lba());
        }
    }

    // A read past the end of the namespace is taken, and ends with "LBA out of range".
    let io = Io::default();
    assert_eq!(
        rig.read(sectors, blocks, back.as_mut_ptr(), done, io.arg()),
        0
    );
    rig.finish(&io);
    assert_eq!(
        io.ended(),
        (0, sc::LBA_OUT_OF_RANGE.0),
        "past the end of the drive"
    );

    // Memory of the program's own, once the env layer is told of it.
    let own = plain();
    // SAFETY: the range is mapped, on a 2 MiB boundary, and stays mapped for the process.
    assert_eq!(unsafe { s.spdk_mem_register(own, MIB2) }, 0);
    let mut size = BYTES as u64;
    // SAFETY: the range is registered, and `size` is valid for the write.
    let own_physical = unsafe { s.spdk_vtophys(own.cast_const(), &raw mut size) };
    assert_ne!(own_physical, abi::SPDK_VTOPHYS_ERROR, "registered memory");
    let span = primary.span(u64::from(blocks), blocks).expect("inside");
    // SAFETY: the range is this test's own, mapped and writable, and no command names it.
    let own_bytes = unsafe { core::slice::from_raw_parts_mut(own.cast::<u8>(), BYTES) };
    pattern(own_bytes, span, block, 3);
    let io = Io::default();
    assert_eq!(rig.write(span, own, 0, done, io.arg()), 0);
    rig.finish(&io);
    assert_eq!(io.ended(), (0, 0), "a write from registered memory");
    let io = Io::default();
    assert_eq!(
        rig.read(span.lba(), blocks, back.as_mut_ptr(), done, io.arg()),
        0
    );
    rig.finish(&io);
    assert!(back.as_slice() == &*own_bytes, "and it reads back");
    // SAFETY: no command names the range.
    assert_eq!(unsafe { s.spdk_mem_unregister(own, MIB2) }, 0);

    // A pair of 16 requests on a queue of 8 entries: the 17th read is told there is no room.
    let mut qopts = abi::spdk_nvme_io_qpair_opts::default();
    let qsize = size_of::<abi::spdk_nvme_io_qpair_opts>();
    // SAFETY: the controller is attached and `qopts` is valid for a write of its size.
    unsafe { s.spdk_nvme_ctrlr_get_default_io_qpair_opts(c, &raw mut qopts, qsize) };
    let defaults = (qopts.io_queue_size, qopts.io_queue_requests);
    qopts.io_queue_size = 8;
    qopts.io_queue_requests = 16;
    let ios: Vec<Io> = (0..17).map(|_| Io::default()).collect();
    // The commands here bring their own callbacks: the pair lends nothing of its own.
    let narrow_own = Leases::<u32, 1, Completion>::new();
    // SAFETY: this thread alone uses the pair, and `ios` outlives it.
    let small = unsafe {
        QueuePair::polled(
            &s,
            QueuePairSpec {
                controller: &ctrlr,
                opts: Some(&qopts),
            },
            narrow_own,
        )
    }
    .expect("a second pair");
    let narrow = Rig {
        s: &s,
        q: small.as_ptr(),
        ns,
        written: &written,
    };
    let at = primary.start();
    let taken = ios
        .iter()
        .take_while(|io| narrow.read(at, blocks, back.as_mut_ptr(), done, io.arg()) == 0)
        .count();
    assert_eq!(taken, 16);
    assert_eq!(
        narrow.read(at, blocks, back.as_mut_ptr(), done, ios[16].arg()),
        ENOMEM
    );
    let until = Instant::now() + LIMIT;
    let mut most_at_once = 0;
    while ios.iter().map(|io| io.ran.get()).sum::<u32>() < 16 {
        let got = narrow.poll(4);
        assert!((0..=4).contains(&got), "no poll answers more than asked");
        most_at_once = most_at_once.max(got);
        assert!(Instant::now() < until);
    }
    assert!(ios[..16].iter().all(|io| io.ended() == (0, 0)) && ios[16].ran.get() == 0);
    drop(small);

    // A timeout of a microsecond is told in a poll, and the command still succeeds.
    // SAFETY: the callback is sound on this thread and takes no argument.
    unsafe { s.spdk_nvme_ctrlr_register_timeout_callback(c, 1, 1, Some(timed_out), null_mut()) };
    let io = Io::default();
    assert_eq!(rig.read(at, blocks, back.as_mut_ptr(), done, io.arg()), 0);
    rig.finish(&io);
    let timeouts = TIMEOUTS.load(Ordering::Relaxed);
    assert!(timeouts >= 1 && io.ended() == (0, 0));
    // SAFETY: a null callback turns it off.
    unsafe { s.spdk_nvme_ctrlr_register_timeout_callback(c, 0, 0, None, null_mut()) };

    // The timed burst, through a table of a world nobody watches, so that the numbers are
    // the drive's and the driver's: 64 MiB written 32 commands at a time, flushed, then read
    // and written one at a time, then written and read 32 at a time.
    let quiet = All::resolve(&Host).expect("the library is bound already");
    let fast = Rig {
        s: &quiet,
        q: pair.as_ptr(),
        ns,
        written: &written,
    };
    let place = |i: u64| {
        primary
            .span((i.wrapping_mul(7919) % PLACES) * u64::from(blocks), blocks)
            .expect("inside the first range")
    };
    let tally = Tally::default();
    let tallied_by = core::ptr::from_ref(&tally).cast_mut().cast::<c_void>();
    pattern(out.as_mut_slice(), place(0), block, 4);
    // Both buffers by address, for the closures below: while the burst runs, the drive is
    // what reads the one and fills the other.
    let (from, to) = (out.as_mut_ptr(), back.as_mut_ptr());
    let filling = fast.burst(PLACES, 32, &tally, |i| {
        let span = primary
            .span(i * u64::from(blocks), blocks)
            .expect("inside the first range");
        fast.write(span, from, 0, tallied, tallied_by)
    });
    let io = Io::default();
    assert_eq!(fast.flush(&io), 0);
    let flushing = Instant::now();
    fast.finish(&io);
    let flushed = flushing.elapsed();
    assert_eq!(io.ended(), (0, 0));
    let one_at_a_time = |submit: &dyn Fn(u64, &Io) -> c_int| {
        let mut times: Vec<Duration> = (0..4000)
            .map(|i| {
                let (io, asked) = (Io::default(), Instant::now());
                assert_eq!(submit(i, &io), 0);
                while io.ran.get() == 0 {
                    assert!(fast.poll(0) >= 0);
                }
                assert_eq!(io.ended(), (0, 0));
                asked.elapsed()
            })
            .collect();
        times.sort_unstable();
        (times[2000], times[3960])
    };
    let read_one = one_at_a_time(&|i, io| fast.read(place(i).lba(), blocks, to, done, io.arg()));
    let write_one = one_at_a_time(&|i, io| fast.write(place(i), from, 0, done, io.arg()));
    let rewriting = fast.burst(PLACES, 32, &tally, |i| {
        fast.write(place(i), from, 0, tallied, tallied_by)
    });
    let reads = 8 * PLACES;
    let reading = fast.burst(reads, 32, &tally, |i| {
        fast.read(place(i).lba(), blocks, to, tallied, tallied_by)
    });
    assert_eq!(
        (tally.ended.get(), tally.failed.get()),
        (2 * PLACES + reads, 0),
        "every command of the burst ended well"
    );
    // SAFETY: the controller is attached, and this thread polls its admin queue.
    assert!(unsafe { s.spdk_nvme_ctrlr_process_admin_completions(c) } >= 0);

    // A reset with a command out. On a drive the reset makes the program's pairs anew itself,
    // so the pair is not reconnected: its next poll ends the command that was out, as aborted,
    // and what was written is still there.
    let span = primary.span(0, blocks).expect("inside");
    let io = Io::default();
    assert_eq!(
        rig.read(span.lba(), blocks, back.as_mut_ptr(), done, io.arg()),
        0
    );
    let resetting = Instant::now();
    // SAFETY: no other thread uses the controller or its pair.
    assert_eq!(unsafe { s.spdk_nvme_ctrlr_reset(c) }, 0);
    let reset = resetting.elapsed();
    let at_reset = io.ran.get();
    let got = rig.poll(0);
    assert!(got >= 0, "the reset made the pair anew: {got}");
    assert_eq!(io.ran.get(), 1, "the command out ended once, by then");
    let out_ended = io.ended();
    assert!(
        out_ended.0 == 0
            && [sc::ABORTED_BY_REQUEST.0, sc::ABORTED_SQ_DELETION.0].contains(&out_ended.1),
        "aborted: {out_ended:?}"
    );
    // SAFETY: the controller is attached.
    let again = unsafe { s.spdk_nvme_ctrlr_get_ns(c, first) };
    assert!(!again.is_null());
    let rig = Rig { ns: again, ..rig };
    back.as_mut_slice().fill(0xee);
    let io = Io::default();
    assert_eq!(
        rig.read(span.lba(), blocks, back.as_mut_ptr(), done, io.arg()),
        0
    );
    rig.finish(&io);
    assert_eq!(io.ended(), (0, 0), "a read after the reset");
    assert!(
        back.as_slice() == out.as_slice(),
        "after the reset the first blocks read back as the burst last wrote them"
    );

    // The blocks beside the ranges are as they were.
    assert!(
        neighbours(&rig, &mut back) == before,
        "the blocks next to the ranges did not change"
    );

    // Every write this test made, and every write the world was told of, against the ranges.
    let written = written.into_inner();
    let inside = |lba: u64, n: u64| ranges.iter().any(|range| range.holds(lba, n));
    assert!(
        written
            .iter()
            .all(|span| inside(span.lba(), u64::from(span.blocks()))),
        "a write outside the ranges"
    );
    let told: Vec<(u64, u64)> = watch
        .lines()
        .iter()
        .filter(|line| line.starts_with("spdk.spdk_nvme_ns_cmd_write "))
        .map(|line| {
            let number = |key: &str| {
                line.split_whitespace()
                    .find_map(|word| word.strip_prefix(key))
                    .and_then(|n| n.parse::<u64>().ok())
                    .unwrap_or_else(|| panic!("no `{key}` in what the world was shown: {line}"))
            };
            (number("lba="), number("lba_count="))
        })
        .collect();
    // The 64 timed single writes are among them.
    let through_watch = ranges.len() * 4 + 64 + 1;
    assert_eq!(
        told.len(),
        through_watch,
        "the writes the world was told of"
    );
    assert!(told.iter().all(|(lba, n)| inside(*lba, *n)), "{told:?}");
    assert_eq!(
        written.len() as u64,
        through_watch as u64 + 2 * PLACES + 4000,
        "and the burst's"
    );
    let (low, high) = written.iter().fold((u64::MAX, 0), |(low, high), span| {
        (
            low.min(span.lba()),
            high.max(span.lba() + u64::from(span.blocks())),
        )
    });

    // The drain, at the controller's word: a pair of its own with eight reads out, then a raw
    // Delete SQ (acknowledged), the completions reaped, a raw Delete CQ, and the free. Each read
    // ends at the device's own completion or at the acknowledged delete; nothing is leaked.
    let ended = RefCell::new(Vec::new());
    let mut seen = |buf: Dma<_>, c: Completion, _: &mut Within<'_, _, _, 8>| {
        ended.borrow_mut().push((c.ended(), c.cpl.status_raw >> 1));
        drop(buf);
    };
    let at = Blocks {
        ns: again,
        lba: span.lba(),
        count: blocks,
        flags: 0,
    };
    let pair_spec = QueuePairSpec {
        controller: &ctrlr,
        opts: None,
    };
    // SAFETY: this thread alone uses the pair.
    let mut draining =
        unsafe { QueuePair::new(&s, pair_spec, Leases::<Dma<_>, 8, Completion>::new()) }
            .expect("a pair");
    for _ in 0..8 {
        // SAFETY: the env layer is started; the buffer is the pair's until its completion.
        let buf = unsafe { Dma::new(&s, page) }.expect("memory");
        // SAFETY: the namespace is the controller's, not reset since it was found again, and
        // the buffer is `blocks` of its blocks.
        unsafe { draining.read(&s, at, buf, &mut seen) }.expect("queued");
    }
    let draining_at = Instant::now();
    // SAFETY: this thread alone uses the controller and its pairs; no admin callback of the
    // test's is out.
    let end = unsafe { draining.drain(&s, Duration::from_secs(5), &mut seen) };
    let drain_took = draining_at.elapsed();
    assert_eq!(
        (end.delete_sq, end.delete_cq, end.reset),
        (Some(Answered::Done), Some(Answered::Done), None),
        "{end:?}"
    );
    assert_eq!(
        (end.ledger.out, end.ledger.abandoned, end.leaked),
        (0, 0, 0),
        "{end:?}"
    );
    let ends = ended.take();
    assert_eq!(ends.len(), 8, "{ends:?}");
    assert!(
        ends.iter()
            .all(|(e, _)| matches!(e, Ended::Device | Ended::DestroyAcked)),
        "each at the device's word or the acknowledged delete: {ends:?}"
    );
    let by_device = ends.iter().filter(|(e, _)| *e == Ended::Device).count();

    // The queue identifier is free again: the next pair is given it, and its queues are made
    // anew (a Delete CQ left undone would refuse the Create CQ), and a read on it succeeds.
    // SAFETY: this thread alone uses the pair.
    let mut again_pair =
        unsafe { QueuePair::new(&s, pair_spec, Leases::<Dma<_>, 8, Completion>::new()) }
            .expect("a pair on the same queue identifier");
    // SAFETY: the pair is live.
    let qid = unsafe { s.spdk_nvme_qpair_get_id(again_pair.as_ptr()) };
    assert_eq!(qid, end.qid, "the drained pair's identifier is given again");
    // SAFETY: as the drained pair's reads.
    let buf = unsafe { Dma::new(&s, page) }.expect("memory");
    // SAFETY: as above.
    unsafe { again_pair.read(&s, at, buf, &mut seen) }.expect("queued");
    let until = Instant::now() + LIMIT;
    while ended.borrow().is_empty() {
        // SAFETY: the pair is this thread's.
        assert!(unsafe { again_pair.poll(&s, 0, &mut seen) } >= 0);
        assert!(Instant::now() < until, "no completion within {LIMIT:?}");
    }
    assert_eq!(
        ended.take(),
        [(Ended::Device, 0)],
        "a read on the reused queue"
    );

    // A reset while another pair is live, with reads out on it (the protocol's rule 4): its
    // software aborts end Reset (the reset read RDY = 0 after they were submitted), or the
    // device completed them first; none is held.
    for _ in 0..4 {
        // SAFETY: as above.
        let buf = unsafe { Dma::new(&s, page) }.expect("memory");
        // SAFETY: as above.
        unsafe { again_pair.read(&s, at, buf, &mut seen) }.expect("queued");
    }
    let generation = again_pair.during(&mut seen, || {
        // SAFETY: no other thread uses the controller or its pairs, and the pair's door is
        // open for what the reset ends.
        unsafe { ctrlr.reset(&s) }.expect("the reset")
    });
    assert_eq!((generation, ctrlr.epoch()), (1, 1));
    let until = Instant::now() + LIMIT;
    while ended.borrow().len() < 4 {
        // SAFETY: the pair is this thread's; after the reset the driver ends its commands here.
        let _ = unsafe { again_pair.poll(&s, 0, &mut seen) };
        assert!(
            Instant::now() < until,
            "the reads out at the reset did not end: {:?}",
            ended.borrow()
        );
    }
    let reset_ends = ended.take();
    assert!(
        reset_ends
            .iter()
            .all(|(e, _)| matches!(e, Ended::Device | Ended::Reset)),
        "{reset_ends:?}"
    );
    assert_eq!(again_pair.held(), 0);
    // SAFETY: this thread alone uses the controller and its pairs.
    let end_again = unsafe { again_pair.drain(&s, Duration::from_secs(5), &mut seen) };
    assert_eq!(end_again.delete_sq, Some(Answered::Done), "{end_again:?}");

    // A drain given no time: the Delete SQ goes unanswered (or is answered at once), and the
    // controller is reset before the pair's rings are freed. Every read ends at the device's
    // word or at the reset, and none is leaked.
    // SAFETY: this thread alone uses the pair.
    let mut hurried =
        unsafe { QueuePair::new(&s, pair_spec, Leases::<Dma<_>, 8, Completion>::new()) }
            .expect("a pair");
    for _ in 0..4 {
        // SAFETY: as the drained pair's reads.
        let buf = unsafe { Dma::new(&s, page) }.expect("memory");
        // SAFETY: as above.
        unsafe { hurried.read(&s, at, buf, &mut seen) }.expect("queued");
    }
    // SAFETY: this thread alone uses the controller and its pairs.
    let hurried_end = unsafe { hurried.drain(&s, Duration::ZERO, &mut seen) };
    let hurried_ends = ended.take();
    match hurried_end.delete_sq {
        Some(Answered::Done) => assert_eq!(hurried_end.reset, None, "{hurried_end:?}"),
        _ => assert_eq!(hurried_end.reset, Some(Ok(2)), "{hurried_end:?}"),
    }
    assert_eq!(hurried_end.leaked, 0, "{hurried_end:?}");
    assert_eq!(hurried_ends.len(), 4, "{hurried_ends:?}");
    assert!(
        hurried_ends
            .iter()
            .all(|(e, _)| matches!(e, Ended::Device | Ended::Reset | Ended::DestroyAcked)),
        "{hurried_ends:?}"
    );
    println!(
        "drive: a drain with no time: Delete SQ {:?}, reset {:?}, reads ended {hurried_ends:?}",
        hurried_end.delete_sq, hurried_end.reset
    );
    println!(
        "drive: drain of 8 reads {drain_took:?} ({by_device} by the device, {} by the delete), qid {} reused; reset with 4 out: {reset_ends:?}",
        8 - by_device,
        end.qid
    );

    drop(pair);
    drop((out, back));
    let seen = |entry: &str| {
        let seen = watch.of(entry);
        (seen.entered, seen.succeeded, seen.refused)
    };
    assert_eq!(seen("spdk.spdk_nvme_ctrlr_alloc_io_qpair"), (5, 5, 0));
    assert_eq!(seen("spdk.spdk_nvme_ctrlr_free_io_qpair"), (5, 5, 0));
    assert_eq!(seen("spdk.spdk_zmalloc"), seen("spdk.spdk_free"));
    let detaching = Instant::now();
    ctrlr.detach().expect("the drive detaches");
    let detached = detaching.elapsed();
    assert_eq!(seen("spdk.spdk_nvme_connect"), (1, 1, 0));
    assert_eq!(seen("spdk.spdk_nvme_detach"), (1, 1, 0));

    let per_second = |count: u64, took: Duration| (count as f64 / took.as_secs_f64()).round();
    for range in &ranges {
        println!(
            "drive: range `{}`: blocks {}..{} of {}",
            range.label,
            range.start(),
            range.end(),
            sectors
        );
    }
    took.iter_mut().for_each(|times| times.sort_unstable());
    println!(
        "drive: {model} {serial} at {}: {sectors} blocks of {sector} bytes, volatile cache {cache}, largest \
         transfer {most} bytes, queue {defaults:?}; attached in {attached:.1?}, detached in {detached:.1?}; \
         {} writes, all inside the ranges, lowest block {low}, highest {high}; {} single writes with no \
         flag (into the drive's volatile cache where it has one) took {:.1?} to {:.1?}, median {:.1?}, \
         and {} with force unit access {:.1?} to {:.1?}, median {:.1?}; at most {most_at_once} completions a \
         poll of 4; {timeouts} timeout(s); reset in {reset:.1?}, the command out ended {out_ended:?} \
         ({at_reset} inside the reset), namespace pointer {}",
        primary.pci,
        written.len(),
        took[0].len(),
        took[0][0],
        took[0][took[0].len() - 1],
        took[0][took[0].len() / 2],
        took[1].len(),
        took[1][0],
        took[1][took[1].len() - 1],
        took[1][took[1].len() / 2],
        if again == ns { "the same" } else { "another" },
    );
    println!(
        "drive: 4 KiB, one at a time: read median {:.1?} (99th {:.1?}); write median {:.1?} (99th {:.1?}), \
         which is the time into the drive's volatile cache where it has one (no flag, no flush), not \
         to its medium; 32 at a time: {} reads a second; the first 64 MiB of writes, in block order, \
         {} a second, and 64 MiB again, scattered, {} a second (why the first pass differs is not \
         measured here); flush after the first {flushed:.1?}",
        read_one.0,
        read_one.1,
        write_one.0,
        write_one.1,
        per_second(reads, reading),
        per_second(PLACES, filling),
        per_second(PLACES, rewriting),
    );

    // Two threads drain pairs of one controller at once, each its own, while a third polls its
    // own pair: one drain has no time, so its Delete SQ goes unanswered and it resets the
    // controller, which holds every pair and the admin queue until its epoch is stored; the
    // other drains in the ordinary way, its admin commands holding the admin queue. Nothing
    // races, each read ends, and nothing is kept.
    {
        // SAFETY: the env layer is started in this process and world, and the drive is free.
        let ctrlr = unsafe { Controller::new(&s, &env, spec) }.expect("the drive attaches again");
        // SAFETY: the controller is attached.
        let ns = unsafe { s.spdk_nvme_ctrlr_get_ns(ctrlr.as_ptr(), first) };
        let at = Across(Blocks { ns, ..at });
        let (ctrlr, s) = (&ctrlr, &s);
        let started = Barrier::new(3);
        let started = &started;
        let resets_before = ctrlr.resets_started();
        let outcome = thread::scope(|scope| {
            let run = |deadline: Option<Duration>| {
                scope.spawn(move || {
                    let at = at.blocks();
                    let ended = RefCell::new(Vec::new());
                    let mut seen = |buf: Dma<_>, c: Completion, _: &mut Within<'_, _, _, 8>| {
                        ended.borrow_mut().push(c.ended());
                        drop(buf);
                    };
                    let spec = QueuePairSpec {
                        controller: ctrlr,
                        opts: None,
                    };
                    // SAFETY: this thread alone uses the pair.
                    let mut pair =
                        unsafe { QueuePair::new(s, spec, Leases::<Dma<_>, 8, Completion>::new()) }
                            .expect("a pair");
                    for _ in 0..4 {
                        // SAFETY: as the drained pairs' reads.
                        let buf = unsafe { Dma::new(s, page) }.expect("memory");
                        // SAFETY: as above.
                        unsafe { pair.read(s, at, buf, &mut seen) }.expect("queued");
                    }
                    started.wait();
                    if deadline.is_none() {
                        // The poller: it polls its pair across the other two drains.
                        let until = Instant::now() + LIMIT;
                        while ended.borrow().len() < 4 && Instant::now() < until {
                            // SAFETY: the pair is this thread's.
                            let _ = unsafe { pair.poll(s, 0, &mut seen) };
                        }
                    }
                    // SAFETY: the pair is this thread's; the controller's other pairs and
                    // drains run on the other threads, which the drain's holds keep apart; no
                    // raw row is used.
                    let end = unsafe {
                        pair.drain(s, deadline.unwrap_or(Duration::from_secs(5)), &mut seen)
                    };
                    (end, ended.into_inner())
                })
            };
            let hurried = run(Some(Duration::ZERO));
            let ordinary = run(Some(Duration::from_secs(5)));
            let poller = run(None);
            [hurried, ordinary, poller].map(|thread| thread.join().expect("the thread"))
        });
        for (end, ended) in &outcome {
            assert_eq!(end.leaked, 0, "nothing kept: {end:?}");
            assert!(
                !matches!(end.reset, Some(Err(_))),
                "no reset failed: {end:?}"
            );
            assert_eq!(ended.len(), 4, "each read ended: {end:?} {ended:?}");
        }
        let resets = ctrlr.resets_started() - resets_before;
        let hurried = &outcome[0].0;
        if hurried.delete_sq != Some(Answered::Done) {
            assert!(resets >= 1, "the hurried drain reset: {hurried:?}");
        }
        println!(
            "drive: two drains and a poller on three threads at once: hurried {:?} reset {:?}, \
             ordinary {:?}, poller ended {:?}; {resets} reset(s), every read ended, none kept",
            hurried.delete_sq, hurried.reset, outcome[1].0.delete_sq, outcome[2].1,
        );
    }

    // A drain whose reset fails (the reset refused here by the test's observer, as a drive
    // that does not come back would answer): the pair is not freed, what it holds is kept,
    // and the controller keeps a count for good, so dropping the program's last count
    // detaches nothing that could free the pair and run its commands' callbacks.
    // SAFETY: the env layer is started in this process and world, and the drive is free.
    let ctrlr = unsafe { Controller::new(&s, &env, spec) }.expect("the drive attaches again");
    // SAFETY: the controller is attached.
    let ns = unsafe { s.spdk_nvme_ctrlr_get_ns(ctrlr.as_ptr(), first) };
    let at = Blocks { ns, ..at };
    let ends = RefCell::new(Vec::new());
    let mut on_end = |buf: Dma<_>, c: Completion, _: &mut Within<'_, _, _, 8>| {
        ends.borrow_mut().push(c.ended());
        drop(buf);
    };
    let orphan_spec = QueuePairSpec {
        controller: &ctrlr,
        opts: None,
    };
    // SAFETY: this thread alone uses the pair.
    let mut orphan =
        unsafe { QueuePair::new(&s, orphan_spec, Leases::<Dma<_>, 8, Completion>::new()) }
            .expect("a pair");
    for _ in 0..4 {
        // SAFETY: as the drained pairs' reads.
        let buf = unsafe { Dma::new(&s, page) }.expect("memory");
        // SAFETY: as above.
        unsafe { orphan.read(&s, at, buf, &mut on_end) }.expect("queued");
    }
    watch.refuse_next("spdk.spdk_nvme_ctrlr_reset", "ENXIO");
    // SAFETY: this thread alone uses the controller and its pairs.
    let orphaned = unsafe { orphan.drain(&s, Duration::ZERO, &mut on_end) };
    let ended_first = ends.borrow().len();
    if orphaned.delete_sq == Some(Answered::Done) {
        println!("drive: the Delete SQ was answered at once: no reset to fail ({orphaned:?})");
        drop(ctrlr);
    } else {
        assert!(matches!(orphaned.reset, Some(Err(_))), "{orphaned:?}");
        assert_eq!(
            orphaned.leaked as usize + ended_first,
            4,
            "each read ended or kept: {orphaned:?}"
        );
        assert_eq!(
            ctrlr.counts(),
            2,
            "the drain kept its count of the controller"
        );
        // The pairs below are kept for good, as the orphan is: this controller stays attached.
        let said = a_reset_not_made_through_devlib_holds_its_aborts(&s, &ctrlr, at, page);
        println!("{said}");
        let said = owners_rule_and_unwinds(&s, &ctrlr, at, page, &watch);
        println!("{said}");
        let detaches = seen("spdk.spdk_nvme_detach");
        drop(ctrlr);
        assert_eq!(
            seen("spdk.spdk_nvme_detach"),
            detaches,
            "the last count of the program detaches nothing"
        );
        println!(
            "drive: a drain whose reset failed: {orphaned:?}; {ended_first} read(s) ended, the \
             rest kept; dropping the program's last count detached nothing"
        );
    }
}

/// The owner's rule on the drive, then unwinds through drains whose reset fails.
///
/// Inside a handler of pair P, every touch of another pair of the controller is refused
/// before any call: a submit (`InHandler`, the buffer back), a poll (`-EDEADLK`), making a
/// pair (`EDEADLK`), a reset (`EBUSY`), and a drop, which keeps the sibling for good (its
/// count stays). Then a handler's panic, and a polled sink's, unwind through a drain whose
/// reset failed: the drain's count of the controller is kept, not dropped with the unwind.
fn owners_rule_and_unwinds<W: worldports::World>(
    s: &common::Bound<W>,
    ctrlr: &Controller<W>,
    at: Blocks,
    page: DmaSpec,
    watch: &Watch,
) -> String {
    let made = |leases| {
        let spec = QueuePairSpec {
            controller: ctrlr,
            opts: None,
        };
        // SAFETY: this thread alone uses the pair.
        unsafe { QueuePair::polled(s, spec, leases) }.expect("a pair")
    };
    let sibling = RefCell::new(Some(made(Leases::<Dma<_>, 8, Completion>::new())));
    let seen_inside = RefCell::new(Vec::new());
    let mut touch = |buf: Dma<_>, _: Completion, _: &mut Within<'_, _, _, 8>| {
        drop(buf);
        let mut slot = sibling.borrow_mut();
        let q = slot.as_mut().expect("the sibling");
        // SAFETY: as the drained pairs' reads.
        let spare = unsafe { Dma::new(s, page) }.expect("memory");
        // SAFETY: as above; refused before any call.
        let submit = unsafe { q.read(s, at, spare) };
        // SAFETY: as above.
        let poll = unsafe { q.poll(s, 0) };
        let spec = QueuePairSpec {
            controller: ctrlr,
            opts: None,
        };
        // SAFETY: as above.
        let new = unsafe { QueuePair::polled(s, spec, Leases::<Dma<W>, 8, Completion>::new()) };
        // SAFETY: refused before any call.
        let reset = unsafe { ctrlr.reset(s) };
        let counts = ctrlr.counts();
        drop(slot.take());
        seen_inside.borrow_mut().push((
            matches!(submit, Err(devlib::lease::SubmitError::InHandler(_))),
            poll,
            new.err().and_then(|e| e.error().raw_os_error()),
            reset.err().and_then(|e| e.raw_os_error()),
            ctrlr.counts() == counts,
        ));
    };
    let spec = QueuePairSpec {
        controller: ctrlr,
        opts: None,
    };
    // SAFETY: this thread alone uses the pair.
    let mut p =
        unsafe { QueuePair::new(s, spec, Leases::<Dma<_>, 8, Completion>::new()) }.expect("a pair");
    // SAFETY: as the drained pairs' reads.
    let buf = unsafe { Dma::new(s, page) }.expect("memory");
    // SAFETY: as above.
    unsafe { p.read(s, at, buf, &mut touch) }.expect("queued");
    let until = Instant::now() + LIMIT;
    while seen_inside.borrow().is_empty() && Instant::now() < until {
        // SAFETY: the pair is this thread's.
        let _ = unsafe { p.poll(s, 0, &mut touch) };
    }
    drop(p);
    let deadlock = -libc::EDEADLK;
    assert_eq!(
        *seen_inside.borrow(),
        [(true, deadlock, Some(libc::EDEADLK), Some(libc::EBUSY), true)],
        "inside a handler: submit InHandler, poll -EDEADLK, make EDEADLK, reset EBUSY, the \
         dropped sibling kept"
    );

    // A handler's panic through an inline drain whose reset fails.
    let spec = QueuePairSpec {
        controller: ctrlr,
        opts: None,
    };
    // SAFETY: this thread alone uses the pair.
    let mut r =
        unsafe { QueuePair::new(s, spec, Leases::<Dma<_>, 8, Completion>::new()) }.expect("a pair");
    let mut panicking = |buf: Dma<_>, _: Completion, _: &mut Within<'_, _, _, 8>| {
        drop(buf);
        panic!("the handler fails on the first completion");
    };
    for _ in 0..4 {
        // SAFETY: as the drained pairs' reads.
        let buf = unsafe { Dma::new(s, page) }.expect("memory");
        // SAFETY: as above.
        unsafe { r.read(s, at, buf, &mut panicking) }.expect("queued");
    }
    thread::sleep(Duration::from_millis(20));
    let before = ctrlr.counts();
    watch.refuse_next("spdk.spdk_nvme_ctrlr_reset", "ENXIO");
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: this thread alone uses the controller and its pairs.
        unsafe { r.drain(s, Duration::ZERO, &mut panicking) }
    }));
    assert!(unwound.is_err(), "the handler's panic is resumed");
    let inline_kept = ctrlr.counts() == before;

    // A sink's panic through a polled drain whose reset fails.
    let mut q = made(Leases::<Dma<_>, 8, Completion>::new());
    for _ in 0..4 {
        // SAFETY: as the drained pairs' reads.
        let buf = unsafe { Dma::new(s, page) }.expect("memory");
        // SAFETY: as above.
        unsafe { q.read(s, at, buf) }.expect("queued");
    }
    thread::sleep(Duration::from_millis(20));
    let before = ctrlr.counts();
    watch.refuse_next("spdk.spdk_nvme_ctrlr_reset", "ENXIO");
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: as above.
        unsafe {
            q.drain(s, Duration::ZERO, |_buf, _| {
                panic!("the sink fails on the first completion");
            })
        }
    }));
    assert!(unwound.is_err(), "the sink's panic unwinds");
    let polled_kept = ctrlr.counts() == before;
    assert!(
        inline_kept && polled_kept,
        "an unwind keeps what a failed reset keeps"
    );
    format!(
        "drive: inside a handler, a sibling's submit, poll, make, reset and drop are refused; a \
         handler's panic through an inline drain whose reset failed kept the count: \
         {inline_kept}; a sink's through a polled one: {polled_kept}"
    )
}

/// A reset not made through devlib (as an application's timeout handler makes one, with the
/// raw row) moves no epoch: on the PCI bus SPDK's aborts of the commands out are held, not
/// handed back, until a reset of devlib's covers them; then they end `Reset`.
fn a_reset_not_made_through_devlib_holds_its_aborts<W: worldports::World>(
    s: &common::Bound<W>,
    ctrlr: &Controller<W>,
    at: Blocks,
    page: DmaSpec,
) -> String {
    let spec = QueuePairSpec {
        controller: ctrlr,
        opts: None,
    };
    // SAFETY: this thread alone uses the pair.
    let mut q = unsafe { QueuePair::polled(s, spec, Leases::<Dma<_>, 8, Completion>::new()) }
        .expect("a pair");
    for _ in 0..4 {
        // SAFETY: as the drained pairs' reads.
        let buf = unsafe { Dma::new(s, page) }.expect("memory");
        // SAFETY: as above.
        unsafe { q.read(s, at, buf) }.expect("queued");
    }
    let (epoch, started) = (ctrlr.epoch(), ctrlr.resets_started());
    let c = ctrlr.as_ptr();
    // SAFETY: no other thread uses the controller or a pair of it; nothing else resets it.
    let raw = q.during(|| unsafe { s.spdk_nvme_ctrlr_reset(c) });
    assert_eq!(raw, 0);
    let mut device = 0;
    let until = Instant::now() + LIMIT;
    while device + q.held() < 4 {
        // SAFETY: the pair is this thread's.
        assert!(unsafe { q.poll(s, 0) } >= 0);
        while let Some((_, completion)) = q.next() {
            assert_eq!(
                completion.ended(),
                Ended::Device,
                "nothing else is handed back"
            );
            device += 1;
        }
        assert!(Instant::now() < until, "the aborts never came");
    }
    let held = q.held();
    assert_eq!(
        (ctrlr.epoch(), ctrlr.resets_started()),
        (epoch, started),
        "the raw reset moved nothing"
    );
    // A reset of devlib's covers them.
    // SAFETY: as above.
    let generation = q.during(|| unsafe { ctrlr.reset(s) }).expect("a reset");
    let mut reset = 0;
    let until = Instant::now() + LIMIT;
    while device + reset < 4 {
        // SAFETY: as above.
        assert!(unsafe { q.poll(s, 0) } >= 0);
        while let Some((_, completion)) = q.next() {
            assert_eq!(completion.ended(), Ended::Reset);
            reset += 1;
        }
        assert!(
            Instant::now() < until,
            "the held aborts were not handed back"
        );
    }
    assert_eq!((reset, q.held()), (held, 0));
    format!(
        "drive: a reset not made through devlib with 4 reads out: {device} ended by the \
         device, {held} aborts held (epoch {epoch} and {started} resets started, unchanged); a \
         reset of devlib's (generation {generation}) handed them back Reset"
    )
}
