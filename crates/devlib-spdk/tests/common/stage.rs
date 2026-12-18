//! One of SPDK's threads, polled by the test's own OS thread, with the subsystems started on
//! it and a configuration loaded: what a test of the block-device layer stands on.
//!
//! Nothing here runs by itself. A callback of the subsystems or of a bdev runs inside a
//! `spdk_thread_poll` the test makes, or inside the call that asked where nothing had to
//! wait, so each wait is a loop of polls with a time limit.

use core::cell::Cell;
use core::ffi::{c_int, c_void};
use std::time::{Duration, Instant};

use devlib_spdk::abi;
use worldports::World;

use super::Bound;

/// No wait here is longer.
pub const LIMIT: Duration = Duration::from_secs(20);

/// How many requests the bdev layer has in all, and how many of them a thread keeps for
/// itself: small, so that a test can use them up.
pub const REQUESTS: u32 = 16;
/// See [`REQUESTS`].
pub const KEPT: u32 = 4;

/// What runs in the start-up state, before the subsystems start: small pools, so that the
/// whole fits the test's 256 MiB of ordinary memory, and then `more`, the bdev methods a test
/// needs run in that state (each begins with a comma).
pub fn startup(more: &str) -> String {
    format!(
        r#"{{ "subsystems": [
  {{ "subsystem": "iobuf", "config": [
    {{ "method": "iobuf_set_options", "params": {{ "small_pool_count": 1024, "large_pool_count": 128, "small_bufsize": 8192, "large_bufsize": 135168 }} }} ] }},
  {{ "subsystem": "bdev", "config": [
    {{ "method": "bdev_set_options", "params": {{ "bdev_io_pool_size": {REQUESTS}, "bdev_io_cache_size": {KEPT} }} }}{more} ] }} ] }}"#
    )
}

/// The start-up method that tells the NVMe bdev module to send its drives the flushes it is
/// asked for: by default it answers a flush at once and sends nothing. It is registered for
/// both RPC states, and a configuration runs such a method only in the start-up state: loaded
/// after `spdk_rpc_set_state(SPDK_RPC_RUNTIME)` it is skipped, and the load still answers 0.
/// So it goes to [`up_with`], and [`sends_flushes`] says whether it took.
pub const SEND_FLUSHES: &str =
    r#", { "method": "bdev_nvme_set_options", "params": { "enable_flush": true } }"#;

/// Whether the NVMe bdev module sends flushes: its `enable_flush` option, read back with the
/// module's own `spdk_bdev_nvme_get_opts`. The module is a member of the set, so its file is
/// in the process once the library is bound.
///
/// The option is the byte at 128 of the 136 bytes of `struct spdk_bdev_nvme_opts` in SPDK
/// 26.01 (`spdk/module/bdev/nvme.h`, by `offsetof` and `sizeof` compiled against it). The
/// function writes only as many bytes as it is told the structure has.
#[expect(
    clippy::disallowed_methods,
    reason = "the test asks the module itself, beside devlib: the reader is no row of the family"
)]
pub fn sends_flushes() -> bool {
    const SIZE: usize = 136;
    const ENABLE_FLUSH: usize = 128;
    // SAFETY: a C string; nothing is loaded that was not there.
    let module = unsafe {
        libc::dlopen(
            c"libspdk_bdev_nvme.so.8.0".as_ptr(),
            libc::RTLD_NOW | libc::RTLD_NOLOAD,
        )
    };
    assert!(!module.is_null(), "the NVMe bdev module is in the process");
    // SAFETY: the file is open, and the name is a C string.
    let get = unsafe { libc::dlsym(module, c"spdk_bdev_nvme_get_opts".as_ptr()) };
    assert!(!get.is_null(), "the module exports its options' reader");
    // SAFETY: the symbol is `void spdk_bdev_nvme_get_opts(struct spdk_bdev_nvme_opts *,
    // size_t)` in the installed header.
    let get: unsafe extern "C" fn(*mut u8, usize) = unsafe { core::mem::transmute(get) };
    let mut opts = [0_u64; SIZE / 8];
    // SAFETY: `SIZE` bytes, valid for the write, and aligned for any field.
    unsafe { get(opts.as_mut_ptr().cast(), SIZE) };
    let bytes: Vec<u8> = opts.iter().flat_map(|word| word.to_ne_bytes()).collect();
    bytes[ENABLE_FLUSH] != 0
}

/// What a start, a stop or a configuration's load answered: written by its callback.
#[derive(Default)]
pub struct Told(pub Cell<Option<c_int>>);

impl Told {
    pub fn arg(&self) -> *mut c_void {
        core::ptr::from_ref(self).cast_mut().cast()
    }
}

/// The callback of `spdk_subsystem_init` and `spdk_subsystem_load_config`.
pub unsafe extern "C" fn told(rc: c_int, ctx: *mut c_void) {
    // SAFETY: `ctx` is the `Told` the call was given, which outlives the wait for it.
    unsafe { &*ctx.cast::<Told>() }.0.set(Some(rc));
}

/// The callback of `spdk_subsystem_fini`.
pub unsafe extern "C" fn stopped(ctx: *mut c_void) {
    // SAFETY: as `told`'s.
    unsafe { &*ctx.cast::<Told>() }.0.set(Some(0));
}

/// What one request's completion callback saw. It frees nothing: the test reads the request's
/// status and frees it after the poll, so that both calls are told to the test's world.
#[derive(Default)]
pub struct Io {
    pub ran: Cell<u32>,
    pub ok: Cell<Option<bool>>,
    pub request: Cell<Option<*mut abi::spdk_bdev_io>>,
}

impl Io {
    pub fn arg(&self) -> *mut c_void {
        core::ptr::from_ref(self).cast_mut().cast()
    }
}

/// A request's completion callback.
pub unsafe extern "C" fn finished(request: *mut abi::spdk_bdev_io, ok: bool, arg: *mut c_void) {
    // SAFETY: `arg` is the `Io` the request was submitted with, which outlives it.
    let io = unsafe { &*arg.cast::<Io>() };
    io.ran.set(io.ran.get() + 1);
    io.ok.set(Some(ok));
    io.request.set(Some(request));
}

/// An event callback that expects no event.
pub unsafe extern "C" fn no_event(
    event: abi::spdk_bdev_event_type,
    _: *mut abi::spdk_bdev,
    _: *mut c_void,
) {
    panic!("no bdev of a test is removed or resized: {event:?}");
}

/// Polls `thread` until `done`, and answers how many polls it took.
///
/// # Panics
///
/// After [`LIMIT`], naming `what` was waited for.
pub fn poll_until<W: World>(
    s: &Bound<W>,
    thread: *mut abi::spdk_thread,
    what: &str,
    done: impl Fn() -> bool,
) -> u32 {
    let until = Instant::now() + LIMIT;
    let mut polls = 0;
    while !done() {
        // SAFETY: the thread is live and this OS thread alone polls it; every callback due
        // is one of this file's, or the library's own.
        let worked = unsafe { s.spdk_thread_poll(thread, 0, 0) };
        // 0 for nothing done, and otherwise 1 or what a poller of the thread answered.
        assert!(worked >= 0, "{worked}");
        polls += 1;
        assert!(Instant::now() < until, "{what}: not within {LIMIT:?}");
    }
    polls
}

/// Polls `thread` until a poll finds nothing to do, so that what was put or closed is gone.
pub fn settle<W: World>(s: &Bound<W>, thread: *mut abi::spdk_thread) {
    let until = Instant::now() + LIMIT;
    let mut idle = 0;
    while idle < 3 {
        // SAFETY: as `poll_until`'s.
        if unsafe { s.spdk_thread_poll(thread, 0, 0) } == 0 {
            idle += 1;
        } else {
            idle = 0;
        }
        assert!(Instant::now() < until, "the thread never idles");
    }
}

/// Loads a configuration on `thread`, which is current, and answers what its callback was
/// told.
pub fn load<W: World>(s: &Bound<W>, thread: *mut abi::spdk_thread, json: &str) -> c_int {
    let mut bytes = json.as_bytes().to_vec();
    let size = isize::try_from(bytes.len()).expect("a short text");
    let answer = Told::default();
    // SAFETY: the bytes are valid for the call, which copies them; `told` writes `answer`,
    // which outlives the wait below; the application's thread is current.
    unsafe {
        s.spdk_subsystem_load_config(bytes.as_mut_ptr().cast(), size, told, answer.arg(), true);
    }
    assert_eq!(
        answer.0.get(),
        None,
        "a text that parses is answered in a poll"
    );
    poll_until(s, thread, "a configuration's load", || {
        answer.0.get().is_some()
    });
    answer.0.get().expect("told")
}

/// Starts the thread library, makes the application's thread current on this OS thread, and
/// starts the subsystems with small pools. The env layer is started. It answers the thread,
/// in the start-up state: a configuration that makes bdevs needs
/// `spdk_rpc_set_state(SPDK_RPC_RUNTIME)` first.
pub fn up<W: World>(s: &Bound<W>) -> *mut abi::spdk_thread {
    up_with(s, "")
}

/// As [`up`], with `more` run in the start-up state too: see [`startup`].
pub fn up_with<W: World>(s: &Bound<W>, more: &str) -> *mut abi::spdk_thread {
    // SAFETY: the env layer is started, and the thread library is not.
    assert_eq!(unsafe { s.spdk_thread_lib_init(None, 0) }, 0);
    // SAFETY: the library is started; the name is a C string, and null is "any core".
    let thread = unsafe { s.spdk_thread_create(c"devlib".as_ptr(), core::ptr::null()) };
    assert!(!thread.is_null(), "a thread");
    // SAFETY: the thread is live and no OS thread has it.
    unsafe { s.spdk_set_thread(thread) };
    assert_eq!(load(s, thread, &startup(more)), 0, "the start-up methods");
    let answer = Told::default();
    // SAFETY: the application's thread is current; `told` writes `answer`, which outlives
    // the wait below.
    unsafe { s.spdk_subsystem_init(told, answer.arg()) };
    // The answer comes inside the call where every subsystem starts at once, as here, and in
    // a later poll where one waits.
    poll_until(s, thread, "the subsystems' start", || {
        answer.0.get().is_some()
    });
    assert_eq!(answer.0.get(), Some(0), "the subsystems start");
    thread
}

/// Stops the subsystems and ends the thread and the thread library: every descriptor is
/// closed and every channel put. It answers how many polls the thread's exit took.
pub fn down<W: World>(s: &Bound<W>, thread: *mut abi::spdk_thread) -> u32 {
    let answer = Told::default();
    // SAFETY: the application's thread is current and nothing is open; `stopped` writes
    // `answer`, which outlives the wait below.
    unsafe { s.spdk_subsystem_fini(stopped, answer.arg()) };
    poll_until(s, thread, "the subsystems' stop", || {
        answer.0.get().is_some()
    });
    // SAFETY: the thread is this OS thread's current one.
    assert_eq!(unsafe { s.spdk_thread_exit(thread) }, 0);
    // SAFETY: the thread is live.
    let polls = poll_until(s, thread, "the thread's exit", || unsafe {
        s.spdk_thread_is_exited(thread)
    });
    // SAFETY: it has exited, and is not used again.
    unsafe { s.spdk_thread_destroy(thread) };
    // SAFETY: no thread is left but the first, which has exited.
    unsafe { s.spdk_thread_lib_fini() };
    polls
}
