//! What the test on a real drive is made of: a command's record, the rig of handles whose
//! one `write` is the only place a write is submitted, the pattern written, and the start of
//! the env layer on one PCI device.

use core::cell::{Cell, RefCell};
use core::ffi::{c_int, c_void};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU32, Ordering};
use std::path::Path;
use std::time::{Duration, Instant};

use devlib_spdk::{Env, abi};
use worldports::World;

use crate::common::range::{Range, Span};
use crate::common::{Bound, no_standard_input};

/// No wait here is longer.
pub const LIMIT: Duration = Duration::from_secs(20);
pub const ENOMEM: c_int = -12;
pub const MIB2: usize = 1 << 21;
/// A command of the burst: 4 KiB.
pub const BYTES: usize = 4096;
/// How many 4 KiB places the burst uses, from the start of the first range: 64 MiB.
pub const PLACES: u64 = 16_384;

pub static TIMEOUTS: AtomicU32 = AtomicU32::new(0);

/// One command: how often its callback ran, and with what status. The callback writes it
/// while the test holds it, so each field is a cell.
#[derive(Default)]
pub struct Io {
    pub ran: Cell<u32>,
    pub status: Cell<abi::spdk_nvme_status>,
}

impl Io {
    pub fn arg(&self) -> *mut c_void {
        core::ptr::from_ref(self).cast_mut().cast()
    }

    /// The status type and code the command ended with.
    pub fn ended(&self) -> (u32, u32) {
        let status = self.status.get();
        (status.sct().0, u32::from(status.sc()))
    }
}

pub unsafe extern "C" fn done(ctx: *mut c_void, cpl: *const abi::spdk_nvme_cpl) {
    // SAFETY: `ctx` is the `Io` its command was submitted with, which outlives the command.
    let io = unsafe { &*ctx.cast::<Io>() };
    io.ran.set(io.ran.get() + 1);
    // SAFETY: the completion is valid during the call.
    let cpl = unsafe { &*cpl };
    io.status.set(cpl.status());
}

/// The commands of a burst together: how many ended, and how many of them badly.
#[derive(Default)]
pub struct Tally {
    pub ended: Cell<u64>,
    pub failed: Cell<u64>,
}

pub unsafe extern "C" fn tallied(ctx: *mut c_void, cpl: *const abi::spdk_nvme_cpl) {
    // SAFETY: `ctx` is the `Tally` the burst's commands were submitted with, which outlives
    // them.
    let tally = unsafe { &*ctx.cast::<Tally>() };
    // SAFETY: the completion is valid during the call.
    let cpl = unsafe { &*cpl };
    tally.ended.set(tally.ended.get() + 1);
    if cpl.status().is_error() {
        tally.failed.set(tally.failed.get() + 1);
    }
}

pub unsafe extern "C" fn timed_out(
    _: *mut c_void,
    _: *mut abi::spdk_nvme_ctrlr,
    _: *mut abi::spdk_nvme_qpair,
    _: u16,
) {
    TIMEOUTS.fetch_add(1, Ordering::Relaxed);
}

/// The test's handles: a table, and a pair and a namespace of the one attached controller,
/// all live and used by this thread alone; and every span a write was submitted for.
pub struct Rig<'a, W: World> {
    pub s: &'a Bound<W>,
    pub q: *mut abi::spdk_nvme_qpair,
    pub ns: *mut abi::spdk_nvme_ns,
    pub written: &'a RefCell<Vec<Span>>,
}

impl<W: World> Rig<'_, W> {
    /// Submits a write. The only place this test does: what it writes is a span, which only
    /// a range makes, of its own blocks.
    pub fn write(
        &self,
        span: Span,
        from: *mut c_void,
        flags: u32,
        cb: abi::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> c_int {
        self.written.borrow_mut().push(span);
        // SAFETY: the rig's handles are live; `from` is the span's length of memory a device
        // may be given, left alone until `cb` has run, and `arg` outlives the command.
        unsafe {
            self.s.spdk_nvme_ns_cmd_write(
                self.ns,
                self.q,
                from,
                span.lba(),
                span.blocks(),
                cb,
                arg,
                flags,
            )
        }
    }

    /// Submits a read of `blocks` blocks at the drive's block `lba`: anywhere, since a read
    /// changes nothing.
    pub fn read(
        &self,
        lba: u64,
        blocks: u32,
        to: *mut c_void,
        cb: abi::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> c_int {
        // SAFETY: as `write`, for memory the drive fills.
        unsafe {
            self.s
                .spdk_nvme_ns_cmd_read(self.ns, self.q, to, lba, blocks, cb, arg, 0)
        }
    }

    pub fn flush(&self, io: &Io) -> c_int {
        // SAFETY: the rig's handles are live, and `io` outlives the command.
        unsafe {
            self.s
                .spdk_nvme_ns_cmd_flush(self.ns, self.q, done, io.arg())
        }
    }

    pub fn poll(&self, most: u32) -> i32 {
        // SAFETY: the pair is live and this thread's; every callback's state is alive.
        unsafe { self.s.spdk_nvme_qpair_process_completions(self.q, most) }
    }

    /// Polls until `io`'s callback has run: how many polls.
    pub fn finish(&self, io: &Io) -> u32 {
        let until = Instant::now() + LIMIT;
        let mut polls = 0;
        while io.ran.get() == 0 {
            let got = self.poll(0);
            assert!(got >= 0, "the pair failed: {got}");
            polls += 1;
            assert!(Instant::now() < until, "no completion within {LIMIT:?}");
        }
        polls
    }

    /// Keeps `depth` commands out until `count` have ended, each made by `submit` from its
    /// number: how long that took.
    pub fn burst(
        &self,
        count: u64,
        depth: u64,
        tally: &Tally,
        submit: impl Fn(u64) -> c_int,
    ) -> Duration {
        let (begun, from) = (Instant::now(), tally.ended.get());
        let mut sent = 0;
        while tally.ended.get() - from < count {
            while sent < count && sent - (tally.ended.get() - from) < depth {
                assert_eq!(submit(sent), 0, "command {sent} of the burst");
                sent += 1;
            }
            assert!(self.poll(0) >= 0);
            assert!(begun.elapsed() < 3 * LIMIT, "the burst did not end");
        }
        begun.elapsed()
    }
}

/// The text of a field of the identify data: ASCII, padded with spaces.
pub fn text(bytes: &[i8]) -> String {
    bytes
        .iter()
        .map(|b| char::from(b.cast_unsigned()))
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// Fills `to` with a pattern for `span`: every block starts with its own number on the drive
/// and with `pass`, and the rest follows from both, so a block read back from another place,
/// or from another pass, differs.
pub fn pattern(to: &mut [u8], span: Span, block: usize, pass: u64) {
    for (i, bytes) in to.chunks_exact_mut(block).enumerate() {
        let lba = span.lba() + i as u64;
        bytes[..8].copy_from_slice(&lba.to_le_bytes());
        bytes[8..16].copy_from_slice(&pass.to_le_bytes());
        for (j, byte) in bytes[16..].iter_mut().enumerate() {
            *byte = (lba.wrapping_mul(31) ^ pass.wrapping_mul(131)).to_le_bytes()[j % 8]
                ^ j.to_le_bytes()[0];
        }
    }
}

/// How many huge pages of any size are free.
pub fn free_huge_pages() -> u64 {
    let Ok(sizes) = std::fs::read_dir("/sys/kernel/mm/hugepages") else {
        return 0;
    };
    sizes
        .filter_map(Result::ok)
        .filter_map(|size| std::fs::read_to_string(size.path().join("free_hugepages")).ok())
        .filter_map(|free| free.trim().parse::<u64>().ok())
        .sum()
}

/// 2 MiB of the program's own memory on a 2 MiB boundary, never unmapped: not the env layer's.
pub fn plain() -> *mut c_void {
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

/// Starts the env layer for one drive: the PCI bus with that device and no other, and huge
/// pages taken in memory, with no file under a mount this user does not own.
pub fn start_env_on<W: World>(s: &Bound<W>, pci: &mut abi::spdk_pci_addr) -> Env<W> {
    no_standard_input();
    let mut opts = abi::spdk_env_opts::sized();
    // SAFETY: the structure is zeros with its size set.
    unsafe { s.spdk_env_opts_init(&raw mut opts) };
    opts.name = c"devlib-drive".as_ptr();
    opts.core_mask = c"0x1".as_ptr();
    opts.shm_id = -1;
    opts.mem_size = 1024;
    // With the EAL's `--in-memory` the pages are taken with no file; the env layer would
    // otherwise ask for the files to be unlinked, which the EAL refuses beside it.
    opts.hugepage_single_segments = true;
    opts.env_context = c"--in-memory".as_ptr().cast_mut().cast();
    // The device is given this program's addresses through the IOMMU; physical ones are not
    // an ordinary user's to read.
    opts.iova_mode = c"va".as_ptr();
    opts.pci_allowed = pci;
    opts.num_pci_addr = 1;
    // SAFETY: the options came from `spdk_env_opts_init`; each string lives for the process
    // and the address for the call; standard input is `/dev/null`; no other thread calls the
    // library.
    unsafe { Env::init(s, &opts) }.expect("the env layer starts")
}

/// The ranges the test was given, each proven a range of the one drive the kernel described,
/// none sharing a block with another.
pub fn ranges(files: &str, serial: &str) -> Vec<Range> {
    let ranges: Vec<Range> = files
        .split(':')
        .map(|file| Range::read(Path::new(file)).unwrap_or_else(|e| panic!("{e}")))
        .collect();
    let first = &ranges[0];
    for (i, range) in ranges.iter().enumerate() {
        assert_eq!(
            (&range.serial, &range.pci, range.nsid, range.lba_size),
            (&first.serial, &first.pci, first.nsid, first.lba_size),
            "`{}` and `{}` are of one drive",
            range.label,
            first.label
        );
        assert_eq!(
            range.serial, serial,
            "`{}` is a range of the drive the kernel described",
            range.label
        );
        assert!(
            ranges[..i].iter().all(|other| !other.overlaps(range)),
            "`{}` shares no block with another range",
            range.label
        );
    }
    ranges
}

/// Asks `range` for blocks it does not have, each way there is; every one is refused, and no
/// command exists yet that could carry them.
pub fn refuses_what_is_outside(range: &Range) {
    let count = range.count();
    for (offset, blocks) in [
        (count, 1),            // the block after the last
        (count - 7, 8),        // eight that start inside and end one past
        (count - 1, u32::MAX), // far past
        (u64::MAX, 1),         // an offset that wraps
        (u64::MAX - 3, 8),
        (0, 0), // no blocks at all
    ] {
        let refused = range.span(offset, blocks);
        assert!(
            refused.is_err(),
            "{blocks} block(s) at {offset} of `{}`: {refused:?}",
            range.label
        );
    }
    let (first, last) = (
        range.span(0, 8).expect("its first"),
        range.last(8).expect("its last"),
    );
    assert_eq!(
        (first.lba(), last.lba() + 8),
        (range.start(), range.end()),
        "the first and the last eight blocks are the range's ends"
    );
    assert!(range.holds(first.lba(), 8) && range.holds(last.lba(), 8));
    assert!(!range.holds(range.start() - 1, 1) && !range.holds(last.lba(), 9));
}
