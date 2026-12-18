//! The two owners of the block-device layer on the real library: a descriptor and its
//! channels, on a malloc bdev and on an NVMe bdev that reaches a drive over TCP.
//!
//! Each owner gives back what it holds, its drop undoes, a refused creation gives the spec
//! back, and both may be dropped inside a callback that a poll of their thread is running.
//!
//! The NVMe bdev's far end is SPDK's own NVMe-over-TCP target, a helper process on 127.0.0.1
//! that serves memory; where its program is not installed, the malloc bdev alone is used.
//! The env layer starts once per process, so this file is one test. Where SPDK is absent,
//! the test says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::cell::Cell;
use core::ffi::{CStr, c_int, c_void};
use std::path::Path;
use std::time::Duration;

use common::stage::{self, Io, finished, no_event, poll_until, settle};
use common::target::{self, Target};
use common::{Bound, spdk, start_env};
use devlib::test_util::{Watch, absent};
use devlib_spdk::abi;
use devlib_spdk::{BdevDesc, BdevDescSpec, Dma, DmaSpec, IoChannel, IoChannelSpec};
use worldports::World;
use worldports_host::observed;

/// The target is given this long to listen.
const PATIENCE: Duration = Duration::from_secs(10);

fn open(name: &CStr) -> BdevDescSpec<'_> {
    BdevDescSpec {
        name,
        write: true,
        event: no_event,
        ctx: core::ptr::null_mut(),
    }
}

fn told(watch: &Watch, entry: &str) -> u32 {
    watch.of(entry).succeeded
}

/// Polls until `io`'s callback has run, and frees its request: whether it succeeded, and its
/// result as an NVMe status type and code.
fn finish<W: World>(
    s: &Bound<W>,
    thread: *mut abi::spdk_thread,
    ch: &IoChannel<W>,
    io: &Io,
) -> (bool, c_int, c_int) {
    poll_until(s, thread, "a request's callback", || io.ran.get() > 0);
    let request = io
        .request
        .take()
        .expect("the callback was given its request");
    let (mut cdw0, mut sct, mut sc) = (u32::MAX, -1, -1);
    // SAFETY: the request is finished and not yet freed; each pointer is valid for a write.
    unsafe {
        s.spdk_bdev_io_get_nvme_status(request, &raw mut cdw0, &raw mut sct, &raw mut sc);
    }
    // SAFETY: the request is the callback's, owned by nothing else, and the channel it was
    // submitted on is live: the caller holds it. This is the thread that submitted it.
    unsafe { s.spdk_bdev_free_io(request) };
    let _ = ch;
    (io.ok.get().expect("the callback ran"), sct, sc)
}

/// What a message drops when it runs: an owner.
struct Victim<T> {
    held: Cell<Option<T>>,
    ran: Cell<u32>,
}

impl<T> Victim<T> {
    fn of(owner: T) -> Self {
        Self {
            held: Cell::new(Some(owner)),
            ran: Cell::new(0),
        }
    }

    fn arg(&self) -> *mut c_void {
        core::ptr::from_ref(self).cast_mut().cast()
    }
}

/// A message that drops an owner inside the poll that runs it.
unsafe extern "C" fn drops<T>(ctx: *mut c_void) {
    // SAFETY: `ctx` is the `Victim` the message was sent with, which outlives the poll.
    let victim = unsafe { &*ctx.cast::<Victim<T>>() };
    victim.ran.set(victim.ran.get() + 1);
    drop(victim.held.take());
}

/// The owners on the bdev `name`, which has `blocks` blocks of 512 bytes.
fn owners<W: World>(
    s: &Bound<W>,
    watch: &Watch,
    thread: *mut abi::spdk_thread,
    name: &CStr,
    blocks: u64,
) {
    let (put, close) = ("spdk.spdk_put_io_channel", "spdk.spdk_bdev_close");
    let (puts, closes) = (told(watch, put), told(watch, close));
    let ios: [Io; 3] = Default::default();
    let page = DmaSpec {
        len: 4096,
        align: 4096,
        node: None,
    };
    // SAFETY: the env layer is started; each buffer is left alone while a request names it.
    let mut out = unsafe { Dma::new(s, page) }.expect("memory");
    // SAFETY: as above.
    let mut back = unsafe { Dma::new(s, page) }.expect("memory");
    out.as_mut_slice().fill(0xa5);
    out.as_mut_slice()[..13].copy_from_slice(b"SPX 4500 call");

    // A name that is no bdev: the library's own refusal, and the spec comes back.
    // SAFETY: the subsystems are started and the thread is current; no event is expected.
    let none = unsafe { BdevDesc::new(s, open(c"no-such-bdev")) }.expect_err("no such bdev");
    assert_eq!(none.error().raw_os_error(), Some(19), "ENODEV");
    assert_eq!(none.into_spec().name, c"no-such-bdev");

    // SAFETY: as above; the thread stays current for as long as the descriptor lives.
    let desc = unsafe { BdevDesc::new(s, open(name)) }.expect("the bdev opens");
    let d = desc.as_ptr();
    // SAFETY: the descriptor is open.
    let bdev = unsafe { s.spdk_bdev_desc_get_bdev(d) };
    // SAFETY: the bdev is held open by `desc`, here and below.
    let one = unsafe { s.spdk_bdev_get_num_blocks(bdev) };
    // SAFETY: as above.
    let other = unsafe { s.spdk_bdev_get_block_size(bdev) };
    assert_eq!((one, other), (blocks, 512), "{name:?}");
    {
        // SAFETY: the thread that opened is current; no request outlives a channel.
        let ch = unsafe { IoChannel::new(s, IoChannelSpec { desc: &desc }) }.expect("a channel");
        // A thread has one channel to a bdev, counted: a second owner holds the same one.
        // SAFETY: as above.
        let again = unsafe { IoChannel::new(s, IoChannelSpec { desc: &desc }) }.expect("again");
        assert_eq!(again.as_ptr(), ch.as_ptr(), "the same channel, counted");
        drop(again);
        assert_eq!(told(watch, put), puts + 1, "its drop puts its reference");
        let c = ch.as_ptr();

        // Bytes through the owners' pointers: written, flushed, read back.
        // SAFETY: the descriptor and channel are this thread's; the buffer holds 8 blocks and
        // is left alone until `finished` has run; the record outlives the request.
        let rc = unsafe {
            s.spdk_bdev_write_blocks(d, c, out.as_mut_ptr(), 16, 8, finished, ios[0].arg())
        };
        assert_eq!(rc, 0);
        assert_eq!(
            finish(s, thread, &ch, &ios[0]),
            (true, 0, 0),
            "written to {name:?}"
        );
        // SAFETY: as the write's, with no buffer.
        let rc = unsafe { s.spdk_bdev_flush_blocks(d, c, 0, blocks, finished, ios[1].arg()) };
        assert_eq!(rc, 0);
        assert_eq!(finish(s, thread, &ch, &ios[1]), (true, 0, 0), "flushed");
        // SAFETY: as the write's; the buffer is valid for writes of 8 blocks.
        let rc = unsafe {
            s.spdk_bdev_read_blocks(d, c, back.as_mut_ptr(), 16, 8, finished, ios[2].arg())
        };
        assert_eq!(rc, 0);
        assert_eq!(finish(s, thread, &ch, &ios[2]), (true, 0, 0), "read");
        assert_eq!(
            back.as_slice(),
            out.as_slice(),
            "the bytes written to {name:?}"
        );

        // Given up raw, a channel is the program's to put; it hands back its count of the
        // descriptor, held until the put.
        assert_eq!(
            desc.counts(),
            2,
            "the channel holds a count of its descriptor"
        );
        let (raw, held) = ch.into_raw().expect("the last count");
        assert_eq!(told(watch, put), puts + 1, "giving it up puts nothing");
        // SAFETY: the channel is this thread's, with no request out, and not used again.
        unsafe { s.spdk_put_io_channel(raw) };
        assert_eq!(told(watch, put), puts + 2);
        drop(held);
    }
    // Given up raw, a descriptor is the program's to close.
    let raw = desc.into_raw().expect("no channel holds it");
    assert_eq!(told(watch, close), closes, "giving it up closes nothing");
    // SAFETY: the descriptor is open, the thread is the one that opened it, no channel is
    // left, and it is not used again.
    unsafe { s.spdk_bdev_close(raw) };
    assert_eq!(told(watch, close), closes + 1);
    settle(s, thread);

    // Dropped inside a callback that a poll of their thread runs: the channel first, then,
    // in a later message, its descriptor. The put is made inside the poll; the channel
    // itself goes in a poll after it.
    // SAFETY: as the first open's.
    let desc = unsafe { BdevDesc::new(s, open(name)) }.expect("the bdev opens again");
    // SAFETY: as the first channel's.
    let ch = unsafe { IoChannel::new(s, IoChannelSpec { desc: &desc }) }.expect("a channel");
    let victim = Victim::of(ch);
    // SAFETY: the thread is live; the message drops what `victim` holds, which outlives the
    // poll that runs it.
    let sent = unsafe { s.spdk_thread_send_msg(thread, drops::<IoChannel<W>>, victim.arg()) };
    assert_eq!((sent, victim.ran.get(), told(watch, put)), (0, 0, puts + 2));
    // SAFETY: the thread is live and this OS thread alone polls it.
    assert_eq!(unsafe { s.spdk_thread_poll(thread, 0, 0) }, 1);
    assert_eq!(
        (victim.ran.get(), told(watch, put)),
        (1, puts + 3),
        "put inside the poll"
    );
    // SAFETY: as above.
    let worked = unsafe { s.spdk_thread_poll(thread, 0, 0) };
    assert_eq!(worked, 1, "the channel goes in the poll after");
    drop(victim);
    let victim = Victim::of(desc);
    // SAFETY: as the first message's.
    let sent = unsafe { s.spdk_thread_send_msg(thread, drops::<BdevDesc<W>>, victim.arg()) };
    assert_eq!(sent, 0);
    poll_until(s, thread, "the second message", || victim.ran.get() == 1);
    assert_eq!(told(watch, close), closes + 2, "closed inside the poll");
    settle(s, thread);
    drop((out, back));
}

/// With no current thread an open is refused and a close is not made, where SPDK itself would
/// end the process for either.
fn no_thread<W: World>(s: &Bound<W>, watch: &Watch, thread: *mut abi::spdk_thread) {
    let (opens, closes) = ("spdk.spdk_bdev_open_ext", "spdk.spdk_bdev_close");
    // SAFETY: the subsystems are started, the thread is current, no event is expected.
    let desc = unsafe { BdevDesc::new(s, open(c"Malloc0")) }.expect("the bdev opens");
    let raw = desc.as_ptr();
    let before = (told(watch, opens), told(watch, closes));

    // SAFETY: none is current until the next call.
    unsafe { s.spdk_set_thread(core::ptr::null_mut()) };
    for name in [c"Malloc0", c"Nobody"] {
        // SAFETY: as above, but for the thread, which the call asks for first.
        let refused = unsafe { BdevDesc::new(s, open(name)) }.expect_err("no thread is current");
        assert_eq!(refused.error().raw_os_error(), Some(libc::ENOTSUP));
        assert_eq!(refused.into_spec().name, name, "the spec comes back");
    }
    drop(desc);
    assert_eq!(
        (told(watch, opens), told(watch, closes)),
        before,
        "neither call was made"
    );
    // SAFETY: the thread is live.
    unsafe { s.spdk_set_thread(thread) };
    // SAFETY: the drop left the descriptor open; the thread is the one that opened it.
    unsafe { s.spdk_bdev_close(raw) };
    settle(s, thread);
}

#[test]
fn a_descriptor_and_its_channels_are_owned_on_memory_and_over_tcp() {
    let watch = Watch::family("spdk");
    let w = observed! { observer: watch.clone() };
    let Some(s) = spdk(&w) else { return };
    let tgt = match target::program() {
        Some(program) => Some(Target::start(
            &program,
            Path::new(env!("CARGO_TARGET_TMPDIR")),
            PATIENCE,
        )),
        None => {
            absent("SPDK is installed without its nvmf_tgt program: the malloc bdev alone");
            None
        }
    };
    let _env = start_env(&s, c"devlib-desc");
    let thread = stage::up(&s);
    // SAFETY: no configuration is being loaded.
    unsafe { s.spdk_rpc_set_state(abi::SPDK_RPC_RUNTIME) };
    let malloc = r#"{ "subsystems": [ { "subsystem": "bdev", "config": [
  { "method": "bdev_malloc_create", "params": { "name": "Malloc0", "num_blocks": 4096, "block_size": 512 } } ] } ] }"#;
    assert_eq!(stage::load(&s, thread, malloc), 0, "the malloc bdev");
    owners(&s, &watch, thread, c"Malloc0", 4096);

    if let Some(tgt) = &tgt {
        // An NVMe bdev: SPDK's own NVMe driver under the bdev layer, attached over TCP. Its
        // one namespace is the bdev `Nvme0n1`.
        let nvme = format!(
            r#"{{ "subsystems": [ {{ "subsystem": "bdev", "config": [
  {{ "method": "bdev_nvme_attach_controller", "params": {{ "name": "Nvme0", "trtype": "TCP", "adrfam": "IPv4", "traddr": "127.0.0.1", "trsvcid": "{}", "subnqn": "{}" }} }} ] }} ] }}"#,
            tgt.port,
            target::NQN
        );
        assert_eq!(stage::load(&s, thread, &nvme), 0, "the NVMe bdev attaches");
        owners(&s, &watch, thread, c"Nvme0n1", target::BLOCKS);
    }

    let puts = watch.of("spdk.spdk_put_io_channel");
    let closes = watch.of("spdk.spdk_bdev_close");
    let bdevs: u32 = if tgt.is_some() { 2 } else { 1 };
    assert_eq!((puts.succeeded, puts.refused), (3 * bdevs, 0));
    assert_eq!((closes.succeeded, closes.refused), (2 * bdevs, 0));
    no_thread(&s, &watch, thread);
    let exit_polls = stage::down(&s, thread);
    eprintln!(
        "desc: the owners on {bdevs} bdevs (malloc{}); the thread exited after {exit_polls} polls",
        if tgt.is_some() { ", NVMe over TCP" } else { "" }
    );
}
