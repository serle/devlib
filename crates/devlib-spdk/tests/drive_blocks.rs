//! A real NVMe drive through SPDK's block-device layer: the drive attached as an NVMe bdev by
//! its PCI address, its geometry beside what the kernel said before it let go, patterns
//! written and read back at both ends of each range the test was given, a flush, and timed
//! requests.
//!
//! Behind `test_hw`: **it writes to a drive**, under the same rule as `drive.rs`, beside which
//! `tests/drive.sh` runs it. A bdev over a whole namespace has no partitions either, so every
//! write is submitted by one function, [`Blocks::write`], which takes a
//! [`Span`](common::range::Span): blocks a [`Range`](common::range::Range) has already found
//! to be its own. At the end every write made, and every write the world was told of, is
//! checked against the ranges once more.
//!
//! The env layer starts once per process, so this file is one test. Without the variables
//! `tests/drive.sh` sets, or without a free huge page, it says so and passes.

#![cfg(feature = "test_hw")]

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;
#[expect(
    dead_code,
    reason = "the rig is shared with the test on the NVMe driver itself"
)]
#[path = "drive/rig.rs"]
mod rig;

use core::cell::RefCell;
use core::ffi::{c_int, c_void};
use std::ffi::CString;
use std::time::{Duration, Instant};

use common::range::Span;
use common::stage::{self, Io, finished, no_event, poll_until};
use common::{Bound, spdk};
use devlib::test_util::{Watch, absent};
use devlib_spdk::abi::{self, spdk_bdev_io_type as io_type};
use devlib_spdk::{BdevDesc, BdevDescSpec, Dma, DmaSpec, IoChannel, IoChannelSpec};
use rig::{BYTES, free_huge_pages, pattern, ranges, refuses_what_is_outside, start_env_on};
use worldports::World;
use worldports_host::observed;

/// How many timed requests of each kind.
const TIMED: usize = 2000;

/// The test's handles: a table, an open bdev and this thread's channel to it; and every span
/// a write was submitted for.
struct Blocks<'a, W: World> {
    s: &'a Bound<W>,
    thread: *mut abi::spdk_thread,
    desc: *mut abi::spdk_bdev_desc,
    ch: &'a IoChannel<W>,
    written: &'a RefCell<Vec<Span>>,
}

impl<W: World> Blocks<'_, W> {
    /// Submits a write. The only place this test does: what it writes is a span, which only
    /// a range makes, of its own blocks.
    fn write(&self, span: Span, from: *mut c_void, io: &Io) -> c_int {
        self.written.borrow_mut().push(span);
        // SAFETY: the handles are live and this thread's; `from` is the span's length of
        // memory a device may be given, left alone until `finished` has run; `io` outlives
        // the request.
        unsafe {
            self.s.spdk_bdev_write_blocks(
                self.desc,
                self.ch.as_ptr(),
                from,
                span.lba(),
                u64::from(span.blocks()),
                finished,
                io.arg(),
            )
        }
    }

    /// Submits a read of `blocks` blocks at the drive's block `lba`: anywhere, since a read
    /// changes nothing.
    fn read(&self, lba: u64, blocks: u32, to: *mut c_void, io: &Io) -> c_int {
        // SAFETY: as `write`, for memory the drive fills.
        unsafe {
            self.s.spdk_bdev_read_blocks(
                self.desc,
                self.ch.as_ptr(),
                to,
                lba,
                u64::from(blocks),
                finished,
                io.arg(),
            )
        }
    }

    /// Polls until `io`'s callback has run and frees its request: whether it succeeded, and
    /// its NVMe status type and code.
    fn finish(&self, io: &Io) -> (bool, c_int, c_int) {
        poll_until(self.s, self.thread, "a request's callback", || {
            io.ran.get() > 0
        });
        io.ran.set(0);
        let request = io
            .request
            .take()
            .expect("the callback was given its request");
        let (mut cdw0, mut sct, mut sc) = (u32::MAX, -1, -1);
        // SAFETY: the request is finished and not yet freed; each pointer is valid for a write.
        unsafe {
            self.s
                .spdk_bdev_io_get_nvme_status(request, &raw mut cdw0, &raw mut sct, &raw mut sc);
        }
        // SAFETY: the request is the callback's, owned by nothing else, and the channel it was
        // submitted on is live: the caller holds it. This is the thread that submitted it.
        unsafe { self.s.spdk_bdev_free_io(request) };
        let _ = self.ch;
        (io.ok.get().expect("the callback ran"), sct, sc)
    }
}

/// The middle and the 99th of every hundred, of times in any order.
fn middle(times: &mut [Duration]) -> (Duration, Duration) {
    times.sort_unstable();
    (times[times.len() / 2], times[times.len() * 99 / 100])
}

#[expect(
    clippy::too_many_lines,
    reason = "one process, one start of the env layer"
)]
#[test]
fn a_real_drive_is_written_inside_its_ranges_through_a_bdev() {
    let var = |name: &str| std::env::var(name).ok();
    let (Some(files), Some(serial), Some(bytes)) = (
        var("DEVLIB_DRIVE_RANGES"),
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

    let watch = Watch::family("spdk");
    let w = observed! { observer: watch.clone() };
    let Some(s) = spdk(&w) else { return };
    let at = CString::new(primary.pci.as_str()).expect("no NUL");
    let mut pci = abi::spdk_pci_addr::default();
    // SAFETY: `pci` is valid for the write and the address is a C string.
    let parsed = unsafe { s.spdk_pci_addr_parse(&raw mut pci, at.as_ptr()) };
    assert_eq!(parsed, 0, "a PCI address: {}", primary.pci);
    let _env = start_env_on(&s, &mut pci);
    // The module is told to send flushes, in the start-up state, where the method runs: by
    // default it answers a flush at once and sends the drive nothing, and the same method
    // loaded in the run-time state is skipped with no error. Whether it took is read back.
    let thread = stage::up_with(&s, stage::SEND_FLUSHES);
    assert!(
        stage::sends_flushes(),
        "the module's enable_flush option reads back as set before anything is flushed"
    );
    // SAFETY: no configuration is being loaded.
    unsafe { s.spdk_rpc_set_state(abi::SPDK_RPC_RUNTIME) };

    // The drive as an NVMe bdev, attached by the PCI address the ranges name. Its one
    // namespace is the bdev `Drive0n1`.
    let attach = format!(
        r#"{{ "subsystems": [ {{ "subsystem": "bdev", "config": [
  {{ "method": "bdev_nvme_attach_controller", "params": {{ "name": "Drive0", "trtype": "PCIe", "traddr": "{}" }} }} ] }} ] }}"#,
        primary.pci
    );
    let attaching = Instant::now();
    assert_eq!(stage::load(&s, thread, &attach), 0, "the drive attaches");
    let attached = attaching.elapsed();
    assert_eq!(primary.nsid, 1, "the bdev of the first namespace");

    // The records and buffers every request names, before whatever submits.
    let io = Io::default();
    let page = DmaSpec {
        len: BYTES,
        align: 4096,
        node: None,
    };
    // SAFETY: the env layer is started; each buffer is left alone while a request names it.
    let mut out = unsafe { Dma::new(&s, page) }.expect("memory");
    // SAFETY: as above.
    let mut back = unsafe { Dma::new(&s, page) }.expect("memory");
    let written = RefCell::new(Vec::new());

    let spec = BdevDescSpec {
        name: c"Drive0n1",
        write: true,
        event: no_event,
        ctx: core::ptr::null_mut(),
    };
    // SAFETY: the subsystems are started and the thread stays current; no event is expected.
    let desc = unsafe { BdevDesc::new(&s, spec) }.expect("the drive's bdev opens");
    // SAFETY: the descriptor is open.
    let bdev = unsafe { s.spdk_bdev_desc_get_bdev(desc.as_ptr()) };
    // What the bdev says of the drive, beside what the kernel said. Nothing is written
    // before they agree.
    // SAFETY: the bdev is held open by `desc`, here and below.
    let size = unsafe { s.spdk_bdev_get_block_size(bdev) };
    // SAFETY: as above.
    let count = unsafe { s.spdk_bdev_get_num_blocks(bdev) };
    assert_eq!(
        (size, count * u64::from(size)),
        (primary.lba_size, bytes),
        "the drive the kernel described"
    );
    assert!(
        ranges.iter().all(|range| range.end() <= count),
        "every range is inside the bdev"
    );
    // SAFETY: as above.
    let cache = unsafe { s.spdk_bdev_has_write_cache(bdev) };
    // SAFETY: as above.
    let align = unsafe { s.spdk_bdev_get_buf_align(bdev) };
    // SAFETY: as above.
    assert!(unsafe { s.spdk_bdev_io_type_supported(bdev, io_type::FLUSH) });
    // SAFETY: the thread that opened is current; no request outlives the channel.
    let ch = unsafe { IoChannel::new(&s, IoChannelSpec { desc: &desc }) }.expect("a channel");
    let b = Blocks {
        s: &s,
        thread,
        desc: desc.as_ptr(),
        ch: &ch,
        written: &written,
    };

    // A pattern at the first and the last blocks of each range, flushed and read back.
    let mut pass = 0x0b00;
    for range in &ranges {
        for span in [
            range.span(0, blocks).expect("its first blocks"),
            range.last(blocks).expect("its last blocks"),
        ] {
            pass += 1;
            pattern(out.as_mut_slice(), span, block, pass);
            assert_eq!(b.write(span, out.as_mut_ptr(), &io), 0);
            assert_eq!(b.finish(&io), (true, 0, 0), "written at {}", span.lba());
            back.as_mut_slice().fill(0);
            assert_eq!(b.read(span.lba(), blocks, back.as_mut_ptr(), &io), 0);
            assert_eq!(b.finish(&io), (true, 0, 0), "read at {}", span.lba());
            assert_eq!(
                back.as_slice(),
                out.as_slice(),
                "`{}`: the pattern at block {}",
                range.label,
                span.lba()
            );
        }
    }
    let flushing = Instant::now();
    // SAFETY: the handles are live and this thread's; `io` outlives the request.
    let rc =
        unsafe { s.spdk_bdev_flush_blocks(b.desc, b.ch.as_ptr(), 0, count, finished, io.arg()) };
    assert_eq!(rc, 0);
    assert_eq!(b.finish(&io), (true, 0, 0), "flushed");
    let flushed = flushing.elapsed();

    // One request at a time, 4 KiB each, inside the first range: the write, then the read.
    let (mut writes, mut reads) = (Vec::with_capacity(TIMED), Vec::with_capacity(TIMED));
    for i in 0..TIMED {
        let span = primary
            .span(64 + (i as u64 % 1024) * u64::from(blocks), blocks)
            .expect("inside the first range");
        let began = Instant::now();
        assert_eq!(b.write(span, out.as_mut_ptr(), &io), 0);
        assert!(b.finish(&io).0);
        writes.push(began.elapsed());
        let began = Instant::now();
        assert_eq!(b.read(span.lba(), blocks, back.as_mut_ptr(), &io), 0);
        assert!(b.finish(&io).0);
        reads.push(began.elapsed());
    }
    assert_eq!(
        back.as_slice(),
        out.as_slice(),
        "the last block read is the last written"
    );
    let ((write, write99), (read, read99)) = (middle(&mut writes), middle(&mut reads));
    // A second flush, with the timed writes behind it.
    let flushing = Instant::now();
    // SAFETY: as the first flush's.
    let rc =
        unsafe { s.spdk_bdev_flush_blocks(b.desc, b.ch.as_ptr(), 0, count, finished, io.arg()) };
    assert_eq!(rc, 0);
    assert_eq!(b.finish(&io), (true, 0, 0), "flushed again");
    let flushed_after = flushing.elapsed();

    // Every write this test made, and every write the world was told of, against the ranges.
    let spans = written.borrow();
    assert!(
        spans.iter().all(|span| ranges
            .iter()
            .any(|range| range.holds(span.lba(), u64::from(span.blocks())))),
        "every write is inside a range"
    );
    let told = watch.of("spdk.spdk_bdev_write_blocks");
    assert_eq!(
        (told.entered as usize, told.succeeded as usize),
        (spans.len(), spans.len()),
        "the world was told of exactly the writes this test's one write function made"
    );
    assert_eq!(
        watch.of("spdk.spdk_nvme_ns_cmd_write").entered,
        0,
        "no write beside the bdev's"
    );
    let (lowest, highest) = (
        spans.iter().map(|span| span.lba()).min().expect("a write"),
        spans
            .iter()
            .map(|span| span.lba() + u64::from(span.blocks()))
            .max()
            .expect("a write"),
    );

    // The way down: the channel, the descriptor, then the subsystems, which detach the drive.
    drop(ch);
    drop(desc);
    let detaching = Instant::now();
    let exit_polls = stage::down(&s, thread);
    let detached = detaching.elapsed();
    drop((out, back));
    eprintln!(
        "drive: through the bdev layer: {count} blocks of {size} bytes, write cache {cache}, \
         buffers aligned to {align}; attached in {attached:?}, stopped in {detached:?} \
         ({exit_polls} polls for the thread's exit); {} writes, all inside the ranges (lowest \
         block {lowest}, highest {highest}); 4 KiB one at a time: write median {write:?} (99th \
         {write99:?}), read median {read:?} (99th {read99:?}); one flush request each, from submit to callback, with the module's \
         enable_flush option read back as set (the test does not see the drive's own flush \
         command): {flushed:?} after the patterns, {flushed_after:?} after the timed writes",
        spans.len()
    );
}
