//! The block-device layer on the real library, on memory: one of SPDK's threads polled by
//! the test, the subsystems started on it, a malloc bdev and a null bdev made by a JSON
//! configuration, then bytes written, flushed and read back, every refusal the layer gives
//! before a request is queued, the wait for a free request, and the way down again.
//!
//! No device and no helper process: the env layer runs without huge pages and without the
//! PCI bus. It starts once per process, so this file is one test. Where SPDK is absent, the
//! test says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::cell::Cell;
use core::ffi::{c_int, c_void};

use common::stage::{self, Io, KEPT, REQUESTS, finished, no_event, poll_until, settle};
use common::{Bound, spdk, start_env};
use devlib::test_util::{Seen, Watch};
use devlib_spdk::abi::{self, spdk_bdev_io_type as io_type};
use devlib_spdk::{BdevDesc, BdevDescSpec, Dma, DmaSpec, IoChannel, IoChannelSpec};
use worldports::World;
use worldports_host::observed;

/// The bdevs of the test: 16 MiB of memory, and one that takes writes and keeps nothing.
const RUNTIME: &str = r#"{ "subsystems": [ { "subsystem": "bdev", "config": [
  { "method": "bdev_malloc_create", "params": { "name": "Malloc0", "num_blocks": 32768, "block_size": 512 } },
  { "method": "bdev_null_create", "params": { "name": "Null0", "num_blocks": 1024, "block_size": 512 } } ] } ] }"#;

/// How often `entry` was entered, refused, made and answered well, and made and failed.
fn counts(watch: &Watch, entry: &str) -> (u32, u32, u32, u32) {
    let seen = watch.of(entry);
    (seen.entered, seen.refused, seen.succeeded, seen.failed)
}

fn open<'a>(name: &'a core::ffi::CStr, write: bool) -> BdevDescSpec<'a> {
    BdevDescSpec {
        name,
        write,
        event: no_event,
        ctx: core::ptr::null_mut(),
    }
}

/// Polls until `io`'s callback has run, reads the request's status as an NVMe status, and
/// frees the request: whether it succeeded, and the status type and code.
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

unsafe extern "C" fn counted(ctx: *mut c_void) {
    // SAFETY: `ctx` is the cell the call was given, which outlives it.
    let ran = unsafe { &*ctx.cast::<Cell<u32>>() };
    ran.set(ran.get() + 1);
}

#[test]
fn bytes_go_through_a_bdev_and_come_back() {
    let watch = Watch::family("spdk");
    let w = observed! { observer: watch.clone() };
    let Some(s) = spdk(&w) else { return };
    let _env = start_env(&s, c"devlib-blocks");

    // SAFETY: nothing is asked of a thread.
    assert!(unsafe { s.spdk_get_thread() }.is_null(), "none yet");
    let thread = stage::up(&s);
    // SAFETY: as above.
    assert_eq!(unsafe { s.spdk_get_thread() }, thread, "made current");

    // A message runs in a later poll, once, and never inside the send.
    let ran = Cell::new(0_u32);
    let ran_at = core::ptr::from_ref(&ran).cast_mut().cast();
    settle(&s, thread);
    assert_eq!(
        // SAFETY: the thread is live; `counted` writes `ran`, which outlives the poll below.
        unsafe { s.spdk_thread_send_msg(thread, counted, ran_at) },
        0
    );
    assert_eq!(ran.get(), 0, "not inside the send");
    // SAFETY: the thread is live and this OS thread alone polls it.
    let worked = unsafe { s.spdk_thread_poll(thread, 0, 0) };
    assert_eq!((worked, ran.get()), (1, 1), "the poll that ran it did work");

    // In the start-up state a method that makes a bdev is skipped, with no error.
    assert_eq!(stage::load(&s, thread, RUNTIME), 0);
    // SAFETY: the subsystems are started and the thread is current; no event is expected.
    let none = unsafe { BdevDesc::new(&s, open(c"Malloc0", true)) }.expect_err("no bdev yet");
    assert_eq!(none.error().raw_os_error(), Some(19), "ENODEV");
    assert_eq!(none.into_spec().name, c"Malloc0", "the spec comes back");
    // SAFETY: no configuration is being loaded.
    unsafe { s.spdk_rpc_set_state(abi::SPDK_RPC_RUNTIME) };
    assert_eq!(
        stage::load(&s, thread, RUNTIME),
        0,
        "the two bdevs are made"
    );

    // The records and buffers every request names, before whatever submits.
    let ios: Vec<Io> = (0..=REQUESTS + 8).map(|_| Io::default()).collect();
    let mut record = ios.iter();
    let mut next = || record.next().expect("a record");
    let page = DmaSpec {
        len: 4096,
        align: 4096,
        node: None,
    };
    // SAFETY: the env layer is started; each buffer is left alone while a request names it.
    let mut out = unsafe { Dma::new(&s, page) }.expect("memory");
    // SAFETY: as above.
    let mut back = unsafe { Dma::new(&s, page) }.expect("memory");
    out.as_mut_slice().fill(0x5a);
    out.as_mut_slice()[..13].copy_from_slice(b"SPX 4500 call");

    // Open, refused once first.
    watch.refuse_next("spdk.spdk_bdev_open_ext", "ENOMEM");
    // SAFETY: refused, so not made.
    let refused = unsafe { BdevDesc::new(&s, open(c"Malloc0", true)) }.expect_err("refused");
    assert_eq!(refused.error().raw_os_error(), Some(12));
    assert_eq!(refused.to_string(), "spdk.spdk_bdev_open_ext failed");
    // SAFETY: the subsystems are started, the thread stays current, no event is expected.
    let desc = unsafe { BdevDesc::new(&s, open(c"Malloc0", true)) }.expect("the malloc bdev");
    let d = desc.as_ptr();
    // SAFETY: the descriptor is open.
    let bdev = unsafe { s.spdk_bdev_desc_get_bdev(d) };
    assert!(!bdev.is_null());
    // SAFETY: the bdev is held open by `desc`, here and below.
    let one = unsafe { s.spdk_bdev_get_block_size(bdev) };
    // SAFETY: as above.
    let other = unsafe { s.spdk_bdev_get_num_blocks(bdev) };
    assert_eq!((one, other), (512, 32768));
    // SAFETY: as above.
    let align = unsafe { s.spdk_bdev_get_buf_align(bdev) };
    assert!(align.is_power_of_two() && align <= 4096, "{align}");
    // SAFETY: as above.
    let cached = unsafe { s.spdk_bdev_has_write_cache(bdev) };
    for wanted in [io_type::READ, io_type::WRITE, io_type::FLUSH] {
        assert!(
            // SAFETY: as above.
            unsafe { s.spdk_bdev_io_type_supported(bdev, wanted) },
            "{wanted:?}"
        );
    }

    // A channel, refused once first.
    watch.refuse_next("spdk.spdk_bdev_get_io_channel", "FAILED");
    // SAFETY: refused, so not made.
    let refused = unsafe { IoChannel::new(&s, IoChannelSpec { desc: &desc }) }.expect_err("no");
    assert_eq!(refused.to_string(), "spdk.spdk_bdev_get_io_channel failed");
    assert_eq!(refused.into_spec().desc.as_ptr(), d, "the spec comes back");
    // SAFETY: the thread that opened is current and stays so; no request outlives the channel.
    let ch = unsafe { IoChannel::new(&s, IoChannelSpec { desc: &desc }) }.expect("a channel");
    let c = ch.as_ptr();

    // Write, flush, read back.
    let io = next();
    // SAFETY: the descriptor and its channel are this thread's; the buffer holds 8 blocks and
    // is left alone until `finished` has run; `io` outlives the request.
    let rc = unsafe { s.spdk_bdev_write_blocks(d, c, out.as_mut_ptr(), 8, 8, finished, io.arg()) };
    assert_eq!(
        (rc, io.ran.get()),
        (0, 0),
        "queued, and no callback inside the submit"
    );
    assert_eq!(finish(&s, thread, &ch, io), (true, 0, 0), "written");
    let io = next();
    // SAFETY: as the write's, with no buffer.
    let rc = unsafe { s.spdk_bdev_flush_blocks(d, c, 0, 32768, finished, io.arg()) };
    assert_eq!((rc, io.ran.get()), (0, 0));
    assert_eq!(finish(&s, thread, &ch, io), (true, 0, 0), "flushed");
    let io = next();
    // SAFETY: as the write's; the buffer is valid for writes of 8 blocks.
    let rc = unsafe { s.spdk_bdev_read_blocks(d, c, back.as_mut_ptr(), 8, 8, finished, io.arg()) };
    assert_eq!((rc, io.ran.get()), (0, 0));
    assert_eq!(finish(&s, thread, &ch, io), (true, 0, 0), "read");
    assert_eq!(back.as_slice(), out.as_slice(), "the bytes written");

    // What is refused before a request is queued runs no callback.
    let io = next();
    // SAFETY: as the read's; the library refuses the range before it touches the buffer.
    let rc =
        unsafe { s.spdk_bdev_read_blocks(d, c, back.as_mut_ptr(), 32768, 1, finished, io.arg()) };
    assert_eq!(rc, -22, "past the end");
    watch.refuse_next("spdk.spdk_bdev_read_blocks", "ENOMEM");
    // SAFETY: refused, so not made.
    let rc = unsafe { s.spdk_bdev_read_blocks(d, c, back.as_mut_ptr(), 0, 8, finished, io.arg()) };
    assert_eq!(rc, -12);
    {
        // A descriptor opened for reading reads, and neither writes nor flushes.
        // SAFETY: as the first open's.
        let reader = unsafe { BdevDesc::new(&s, open(c"Malloc0", false)) }.expect("a reader");
        // SAFETY: as the first channel's.
        let rch = unsafe { IoChannel::new(&s, IoChannelSpec { desc: &reader }) }.expect("its");
        let (r, rc_) = (reader.as_ptr(), rch.as_ptr());
        // SAFETY: as the write's; refused by the library before anything is queued.
        let rc =
            unsafe { s.spdk_bdev_write_blocks(r, rc_, out.as_mut_ptr(), 0, 8, finished, io.arg()) };
        assert_eq!(rc, -9, "EBADF");
        // SAFETY: as above.
        let rc = unsafe { s.spdk_bdev_flush_blocks(r, rc_, 0, 8, finished, io.arg()) };
        assert_eq!(rc, -9, "EBADF");
        // SAFETY: as the read's.
        let rc =
            unsafe { s.spdk_bdev_read_blocks(r, rc_, back.as_mut_ptr(), 8, 8, finished, io.arg()) };
        assert_eq!(rc, 0);
        assert_eq!(finish(&s, thread, &rch, io), (true, 0, 0));
    }
    assert_eq!(counts(&watch, "spdk.spdk_put_io_channel"), (1, 0, 1, 0));
    assert_eq!(counts(&watch, "spdk.spdk_bdev_close"), (1, 0, 1, 0));

    // The null bdev has no flush: the bdev's own refusal.
    // SAFETY: as the first open's.
    let null = unsafe { BdevDesc::new(&s, open(c"Null0", true)) }.expect("the null bdev");
    // SAFETY: the descriptor is open.
    let null_bdev = unsafe { s.spdk_bdev_desc_get_bdev(null.as_ptr()) };
    // SAFETY: the bdev is held open by `null`.
    assert!(!unsafe { s.spdk_bdev_io_type_supported(null_bdev, io_type::FLUSH) });
    {
        // SAFETY: as the first channel's.
        let nch = unsafe { IoChannel::new(&s, IoChannelSpec { desc: &null }) }.expect("its");
        let io = next();
        // SAFETY: as the flush's; refused by the bdev before anything is queued.
        let rc = unsafe {
            s.spdk_bdev_flush_blocks(null.as_ptr(), nch.as_ptr(), 0, 8, finished, io.arg())
        };
        assert_eq!((rc, io.ran.get()), (-95, 0), "ENOTSUP");
    }

    // Every request the layer has, taken; the next submit is told to wait.
    settle(&s, thread);
    let mut taken = Vec::new();
    let full = loop {
        let io = next();
        // SAFETY: as the read's; the reads all name `back`, which nothing reads meanwhile.
        let rc =
            unsafe { s.spdk_bdev_read_blocks(d, c, back.as_mut_ptr(), 0, 8, finished, io.arg()) };
        if rc != 0 {
            break rc;
        }
        taken.push(io);
        assert!(
            taken.len() <= REQUESTS as usize,
            "more requests than the layer has"
        );
    };
    assert_eq!(full, -12, "ENOMEM: no request is free");
    assert_eq!(
        taken.len(),
        REQUESTS as usize,
        "the pool, of which a thread keeps {KEPT}"
    );
    let waited = Cell::new(0_u32);
    let mut entry = abi::spdk_bdev_io_wait_entry::default();
    entry.bdev = null_bdev;
    entry.cb_fn = Some(counted);
    entry.cb_arg = core::ptr::from_ref(&waited).cast_mut().cast();
    // SAFETY: the channel is this thread's; the entry names another bdev, which is refused.
    let rc = unsafe { s.spdk_bdev_queue_io_wait(bdev, c, &raw mut entry) };
    assert_eq!(rc, -22, "the entry's bdev is not the one waited on");
    entry.bdev = bdev;
    // SAFETY: the entry is filled, stays where it is until `counted` has run, and `waited`
    // outlives that.
    let rc = unsafe { s.spdk_bdev_queue_io_wait(bdev, c, &raw mut entry) };
    assert_eq!((rc, waited.get()), (0, 0), "waiting");
    poll_until(&s, thread, "every read's callback", || {
        taken.iter().all(|io| io.ran.get() == 1)
    });
    assert_eq!(waited.get(), 0, "no request is free until one is freed");
    let mut freed = 0;
    for io in &taken {
        assert_eq!(finish(&s, thread, &ch, io), (true, 0, 0));
        freed += 1;
        assert_eq!(
            waited.get(),
            1,
            "the wait ended inside the first free ({freed})"
        );
    }
    // With a request free, a wait is refused: the submit is simply made again.
    // SAFETY: as above; refused, so the entry is not kept.
    let rc = unsafe { s.spdk_bdev_queue_io_wait(bdev, c, &raw mut entry) };
    assert_eq!(rc, -22);

    // The way down: channels, then descriptors, then the subsystems and the thread.
    drop(ch);
    assert_eq!(counts(&watch, "spdk.spdk_put_io_channel"), (3, 0, 3, 0));
    drop((desc, null));
    assert_eq!(counts(&watch, "spdk.spdk_bdev_close"), (3, 0, 3, 0));
    let exit_polls = stage::down(&s, thread);
    drop((out, back));
    assert_eq!(counts(&watch, "spdk.spdk_free"), (2, 0, 2, 0));

    // Every entry of the threads, the subsystems and the block devices was called.
    for entry in [
        "spdk_thread_lib_init",
        "spdk_thread_lib_fini",
        "spdk_thread_create",
        "spdk_set_thread",
        "spdk_get_thread",
        "spdk_thread_poll",
        "spdk_thread_exit",
        "spdk_thread_is_exited",
        "spdk_thread_destroy",
        "spdk_thread_send_msg",
        "spdk_put_io_channel",
        "spdk_subsystem_init",
        "spdk_subsystem_load_config",
        "spdk_subsystem_fini",
        "spdk_rpc_set_state",
        "spdk_bdev_open_ext",
        "spdk_bdev_close",
        "spdk_bdev_desc_get_bdev",
        "spdk_bdev_get_io_channel",
        "spdk_bdev_get_block_size",
        "spdk_bdev_get_num_blocks",
        "spdk_bdev_get_buf_align",
        "spdk_bdev_has_write_cache",
        "spdk_bdev_io_type_supported",
        "spdk_bdev_read_blocks",
        "spdk_bdev_write_blocks",
        "spdk_bdev_flush_blocks",
        "spdk_bdev_free_io",
        "spdk_bdev_io_get_nvme_status",
        "spdk_bdev_queue_io_wait",
    ] {
        let seen = watch.of(&format!("spdk.{entry}"));
        assert!(seen.succeeded > 0, "{entry} was never made: {seen:?}");
    }
    for once in [
        "spdk.spdk_thread_lib_init",
        "spdk.spdk_thread_lib_fini",
        "spdk.spdk_thread_create",
        "spdk.spdk_thread_exit",
        "spdk.spdk_thread_destroy",
        "spdk.spdk_subsystem_init",
        "spdk.spdk_subsystem_fini",
        "spdk.spdk_rpc_set_state",
    ] {
        assert_eq!(watch.of(once), Seen::ONCE, "{once}");
    }
    assert_eq!(counts(&watch, "spdk.spdk_bdev_open_ext"), (5, 1, 3, 1));
    assert_eq!(
        counts(&watch, "spdk.spdk_bdev_get_io_channel"),
        (4, 1, 3, 0)
    );
    assert_eq!(watch.refused(), 3, "open, channel, read");
    let frees = watch.of("spdk.spdk_bdev_free_io").succeeded;
    assert_eq!(frees, 4 + REQUESTS, "one per request that was queued");
    eprintln!(
        "blocks: a malloc bdev of 32768 blocks of 512 bytes, buffers aligned to {align}, write \
         cache {cached}; {REQUESTS} requests taken before -ENOMEM; the thread exited after \
         {exit_polls} polls"
    );
}
