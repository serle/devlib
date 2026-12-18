//! SPDK's entries, as world calls: the exported functions of the env layer and the NVMe
//! driver, and of the threads, the subsystems and the block-device layer.
//!
//! Every signature is the one in the headers of SPDK 26.01. An entry that says why it failed
//! answers a negated errno; the others answer a null pointer, a bare -1 or all bits set, with
//! no reason anywhere, which is the failure `FAILED`. A row's codes are those of the three
//! transports together (a drive on the PCI bus, RDMA, TCP); where they differ the row says so.
//!
//! An entry that takes a callback never runs it when the call is refused or fails: the
//! callback and its argument are then still the caller's.
//!
//! The rows come in three files: `driver.rs` holds the env layer's and the NVMe driver's for a
//! controller, with the block's own keys, `commands.rs` those for queue pairs, commands and
//! resets, and this one the rest. Those are for a program that goes through
//! SPDK's block devices. Everything there happens on one of SPDK's threads, which is no OS
//! thread: it runs when an OS thread calls `spdk_thread_poll` on it, and a request's callback
//! runs inside such a poll, never inside the submit.

use core::ffi::{c_char, c_int, c_void};

use crate::abi;
use crate::library::Spdk;

#[macro_use]
mod driver;
#[macro_use]
mod commands;

commands_with! {
    // Threads.

    /// Starts the thread library: once, after the env layer and before any thread is made.
    /// `new_thread_fn`, where given, is told of every thread made afterwards. `ctx_sz` bytes
    /// are kept beside each thread for a scheduler. It answers 0, or `-ENOMEM` where the pool
    /// of messages cannot be made.
    ///
    /// # Safety
    ///
    /// The env layer is started and the thread library is not. `new_thread_fn` is sound to
    /// run on any thread that makes an `spdk_thread`, and does not unwind.
    spdk_thread_lib_init: {
        signature: unsafe extern "C" fn(new_thread_fn: Option<abi::spdk_new_thread_fn>, ctx_sz: usize) -> c_int,
        fails: { code: negated_errno }, environmental: [ENOMEM],
        from: "libspdk_thread.so.12.0",
        on: none, moves_ownership: true,
        calls_back: { with: new_thread_fn, times: many, runs_in: Thread },
    },
    /// Stops the thread library and frees the first thread made, which `spdk_thread_destroy`
    /// leaves. Every thread has exited and been destroyed.
    ///
    /// # Safety
    ///
    /// The thread library is started, no thread but the first is left, and that one has
    /// exited. No pointer to a thread is used afterwards.
    spdk_thread_lib_fini: {
        signature: unsafe extern "C" fn() -> (),
        fails: never,
        from: "libspdk_thread.so.12.0",
        on: none, moves_ownership: true, undoes: true,
    },
    /// Makes one of SPDK's threads: a queue of messages that runs when an OS thread polls it.
    /// The first one made is the application's thread, on which the subsystems start. A null
    /// `cpumask` is "any core". Null is the failure, with no reason: no memory, or the
    /// library's `new_thread_fn` refused it. The new thread is not made current: see
    /// `spdk_set_thread`.
    ///
    /// # Safety
    ///
    /// The thread library is started. `name` is null or a C string, and `cpumask` is null or
    /// valid for reads; both are copied.
    spdk_thread_create: {
        signature: unsafe extern "C" fn(name: *const c_char, cpumask: *const abi::spdk_cpuset) -> *mut abi::spdk_thread,
        fails: { sentinel: NULL, code: none }, environmental: [FAILED],
        from: "libspdk_thread.so.12.0",
        on: none, moves_ownership: true,
        dispatches: Thread,
    },
    /// Makes `thread` the calling OS thread's current one: what the bdev layer's calls on this
    /// OS thread then belong to. Null makes none current.
    ///
    /// # Safety
    ///
    /// `thread` is null or a live thread that no other OS thread polls or has as its current.
    spdk_set_thread: {
        signature: unsafe extern "C" fn(thread: *mut abi::spdk_thread) -> (),
        fails: never,
        from: "libspdk_thread.so.12.0",
        on: thread, moves_ownership: false,
        dispatches: none,
    },
    /// The calling OS thread's current `spdk_thread`; null where it has none, which is an
    /// answer.
    ///
    /// # Safety
    ///
    /// The thread library is started.
    spdk_get_thread: {
        signature: unsafe extern "C" fn() -> *mut abi::spdk_thread,
        fails: never,
        from: "libspdk_thread.so.12.0",
        on: none, moves_ownership: false,
    },
    /// Runs the thread: at most `max_msgs` of its messages (0: the library's 8) and its
    /// pollers that are due, with `thread` current for the length of the call. `now` is the
    /// time in ticks, or 0 to have it read. It answers 0 where it did nothing and above 0 where it did
    /// something: 1, or what a poller of the thread answered, which is passed up. This is where the callbacks of the subsystems and of every bdev request run,
    /// and where a channel that was put, and a thread that was told to exit, really go.
    ///
    /// # Safety
    ///
    /// `thread` is live and no other OS thread polls it. Every message and callback due is
    /// sound to run now, on this OS thread, and none destroys `thread`.
    spdk_thread_poll: {
        signature: unsafe extern "C" fn(thread: *mut abi::spdk_thread, max_msgs: u32, now: u64) -> c_int,
        fails: never,
        from: "libspdk_thread.so.12.0",
        on: thread, moves_ownership: true, poll: { empty: 0 },
        dispatches: Thread,
    },
    /// Tells the thread to exit; it answers 0, always. The thread has exited only when
    /// `spdk_thread_is_exited` says so, after more polls, which wait for its channels to be
    /// put and released. The application's thread exits last.
    ///
    /// # Safety
    ///
    /// `thread` is the calling OS thread's current one: the library checks it only in a debug
    /// build.
    spdk_thread_exit: {
        signature: unsafe extern "C" fn(thread: *mut abi::spdk_thread) -> c_int,
        fails: never,
        from: "libspdk_thread.so.12.0",
        on: thread, moves_ownership: true, undoes: true,
        dispatches: none,
    },
    /// Whether the thread has finished exiting, and may be destroyed.
    ///
    /// # Safety
    ///
    /// `thread` is live.
    spdk_thread_is_exited: {
        signature: unsafe extern "C" fn(thread: *mut abi::spdk_thread) -> bool,
        fails: never,
        from: "libspdk_thread.so.12.0",
        on: thread, moves_ownership: false,
        dispatches: none,
    },
    /// Frees an exited thread, and makes none current where it was. The first thread made is
    /// only marked: `spdk_thread_lib_fini` frees it.
    ///
    /// # Safety
    ///
    /// `spdk_thread_is_exited` answered true for `thread`; the library checks it only in a
    /// debug build. The pointer is not used afterwards.
    spdk_thread_destroy: {
        signature: unsafe extern "C" fn(thread: *mut abi::spdk_thread) -> (),
        fails: never,
        from: "libspdk_thread.so.12.0",
        on: thread, moves_ownership: true, undoes: true,
        dispatches: none,
    },
    /// Queues `fn_` to run once, with `ctx`, in a later poll of `thread`; never inside this
    /// call. Any OS thread may send. It answers 0, always: where the message cannot be queued,
    /// or the thread has exited, the library ends the process.
    ///
    /// # Safety
    ///
    /// `thread` is live and has not exited. `fn_` is sound to run on whichever OS thread polls
    /// `thread`, does not unwind, and `ctx` is valid until it has run.
    spdk_thread_send_msg: {
        signature: unsafe extern "C" fn(thread: *const abi::spdk_thread, fn_: abi::spdk_msg_fn, ctx: *mut c_void) -> c_int,
        fails: never,
        from: "libspdk_thread.so.12.0",
        on: thread, moves_ownership: true,
        calls_back: { with: fn_, context: ctx, times: once, runs_in: Thread },
        lends: { memory: [], until: calls_back, refused: handed_back },
        dispatches: none,
    },
    /// Gives a channel back. The channel is released by a message to its thread, so in a later
    /// poll and never inside this call. Called with another thread current, or with none, it
    /// prints an error and releases nothing.
    ///
    /// # Safety
    ///
    /// `ch` is a channel this OS thread's current `spdk_thread` got, with no request out on
    /// it. The pointer is not used afterwards.
    spdk_put_io_channel: {
        signature: unsafe extern "C" fn(ch: *mut abi::spdk_io_channel) -> (),
        fails: never,
        from: "libspdk_thread.so.12.0",
        on: ch, moves_ownership: true, undoes: true,
        dispatches: none,
    },

    // The subsystems.

    /// Starts every subsystem that is loaded, in the order of what each depends on, and then
    /// calls `cb_fn` with 0 or a negated errno: inside this call where no subsystem had to
    /// wait, and otherwise in a later poll of this thread. A subsystem that depends on one
    /// that is not loaded is told as a bare -1, inside the call, which is no errno. Nothing
    /// is answered here. With no current `spdk_thread`, `cb_fn` is not called inside the call, and
    /// nothing says so.
    ///
    /// # Safety
    ///
    /// The calling OS thread's current `spdk_thread` is the application's, and the subsystems
    /// are not started. `cb_fn` is sound to run now and in a poll of that thread, does not
    /// unwind, and `cb_arg` is valid until it has run.
    spdk_subsystem_init: {
        signature: unsafe extern "C" fn(cb_fn: abi::spdk_subsystem_init_fn, cb_arg: *mut c_void) -> (),
        fails: never,
        from: "libspdk_init.so.7.0",
        on: none, moves_ownership: true,
        calls_back: { with: cb_fn, context: cb_arg, times: once, runs_in: Thread },
        lends: { memory: [], until: calls_back, refused: handed_back },
        dispatches: Thread,
    },
    /// Runs a JSON configuration, `json_size` bytes at `json`: each method of each subsystem
    /// in turn, then `cb_fn` with 0 or a negated errno, in a later poll; a text that does not
    /// parse is answered `-EINVAL` inside this call. The library serves the methods to itself
    /// over a socket file of its own under `/var/tmp`, named for the process. A method the RPC
    /// state does not allow is skipped with no error: after `spdk_subsystem_init`, the methods
    /// that make bdevs need `spdk_rpc_set_state(SPDK_RPC_RUNTIME)` first. **A method registered
    /// for both states is run only in the start-up state**: loaded after
    /// `spdk_rpc_set_state(SPDK_RPC_RUNTIME)` it is skipped too, with no error and no log line,
    /// and `cb_fn` is still told 0. The options of a module (`bdev_set_options`,
    /// `bdev_nvme_set_options`) are such methods, so they go in the text loaded before
    /// `spdk_subsystem_init`. With `stop_on_error` the first method that fails ends the run.
    ///
    /// # Safety
    ///
    /// As `spdk_subsystem_init`, with the subsystems started. `json` is valid for reads and
    /// writes of `json_size` bytes for the call, which copies it.
    spdk_subsystem_load_config: {
        signature: unsafe extern "C" fn(json: *mut c_void, json_size: isize, cb_fn: abi::spdk_subsystem_init_fn, cb_arg: *mut c_void, stop_on_error: bool) -> (),
        fails: never,
        from: "libspdk_init.so.7.0",
        on: none, moves_ownership: true,
        calls_back: { with: cb_fn, context: cb_arg, times: once, runs_in: Thread },
        lends: { memory: [], until: calls_back, refused: handed_back },
        dispatches: Thread,
    },
    /// Stops the subsystems, in the reverse of their start, then calls `cb_fn`: inside this
    /// call where none had to wait, and otherwise in a later poll. Every descriptor is closed
    /// and every channel put. With no current `spdk_thread` on the calling OS thread the
    /// library ends the process.
    ///
    /// # Safety
    ///
    /// The calling OS thread's current `spdk_thread` is the application's, and the subsystems
    /// are started. `cb_fn` is sound to run now and in a poll of that thread, does not unwind,
    /// and `cb_arg` is valid until it has run.
    spdk_subsystem_fini: {
        signature: unsafe extern "C" fn(cb_fn: abi::spdk_subsystem_fini_fn, cb_arg: *mut c_void) -> (),
        fails: never,
        from: "libspdk_init.so.7.0",
        on: none, moves_ownership: true, undoes: true,
        calls_back: { with: cb_fn, context: cb_arg, times: once, runs_in: Thread },
        lends: { memory: [], until: calls_back, refused: handed_back },
        dispatches: Thread,
    },
    /// Sets which methods a configuration may run: `abi::SPDK_RPC_STARTUP`, what the library
    /// begins in, or `abi::SPDK_RPC_RUNTIME`.
    ///
    /// # Safety
    ///
    /// No configuration is being loaded.
    spdk_rpc_set_state: {
        signature: unsafe extern "C" fn(state_mask: u32) -> (),
        fails: never,
        from: "libspdk_rpc.so.8.0",
        on: none, moves_ownership: false,
    },

    // Block devices.

    /// Opens the bdev of that name, for reading or for reading and writing, and writes the
    /// descriptor through `desc`. `event_cb` is told, on the thread that opened, of what
    /// happens to the bdev. On a failure nothing is written: `-ENODEV` for a name that is no
    /// bdev, also before the subsystems are up; `-EPERM` for writing to a bdev another module
    /// has claimed; `-EINVAL` for a null `event_cb`, which this signature cannot pass.
    /// With no current `spdk_thread` on the calling OS thread the library answers nothing: it
    /// ends the process (`BdevDesc::new` asks first).
    ///
    /// When the bdev is removed under an open descriptor, `event_cb` is told `REMOVE` once,
    /// and the removal then waits until the descriptor is closed (requests go on working
    /// meanwhile, and the name cannot be opened again); `spdk_subsystem_fini` waits for every
    /// descriptor in the same way, and does not finish while one is open.
    ///
    /// # Safety
    ///
    /// The calling OS thread has a current `spdk_thread`. `bdev_name` is a C string and `desc`
    /// is valid for a write. `event_cb` is sound to run
    /// in a poll of the calling OS thread's current `spdk_thread`, does not unwind, and
    /// `event_ctx` is valid until the descriptor is closed.
    spdk_bdev_open_ext: {
        signature: unsafe extern "C" fn(bdev_name: *const c_char, write: bool, event_cb: abi::spdk_bdev_event_cb_t, event_ctx: *mut c_void, desc: *mut *mut abi::spdk_bdev_desc) -> c_int,
        fails: { code: negated_errno },
        environmental: [ENODEV, ENOMEM, EPERM], misuse: [EINVAL],
        from: "libspdk_bdev.so.19.0",
        on: none, moves_ownership: true, refused_writes: nothing,
        calls_back: { with: event_cb, context: event_ctx, times: many, runs_in: Thread },
    },
    /// Closes a descriptor. Its channels were put first. With no current `spdk_thread` on the
    /// calling OS thread the library ends the process.
    ///
    /// # Safety
    ///
    /// `desc` is open, the calling OS thread's current `spdk_thread` is the one that opened
    /// it, and no channel of it is left. The pointer is not used afterwards.
    spdk_bdev_close: {
        signature: unsafe extern "C" fn(desc: *mut abi::spdk_bdev_desc) -> (),
        fails: never,
        from: "libspdk_bdev.so.19.0",
        on: desc, moves_ownership: true, undoes: true,
        dispatches: none,
    },
    /// The bdev a descriptor is open on: good for as long as the descriptor is.
    ///
    /// # Safety
    ///
    /// `desc` is open.
    spdk_bdev_desc_get_bdev: {
        signature: unsafe extern "C" fn(desc: *mut abi::spdk_bdev_desc) -> *mut abi::spdk_bdev,
        fails: never,
        from: "libspdk_bdev.so.19.0",
        on: desc, moves_ownership: false,
        dispatches: none,
    },
    /// The calling thread's channel to the bdev: what its requests are submitted on. It
    /// belongs to the `spdk_thread` that got it. Null is the failure, with no reason.
    ///
    /// # Safety
    ///
    /// `desc` is open, and the calling OS thread has a current `spdk_thread`.
    spdk_bdev_get_io_channel: {
        signature: unsafe extern "C" fn(desc: *mut abi::spdk_bdev_desc) -> *mut abi::spdk_io_channel,
        fails: { sentinel: NULL, code: none }, environmental: [FAILED],
        from: "libspdk_bdev.so.19.0",
        on: desc, moves_ownership: true,
        dispatches: none,
    },
    /// The size of a block, in bytes.
    ///
    /// # Safety
    ///
    /// `bdev` is a bdev some descriptor holds open.
    spdk_bdev_get_block_size: {
        signature: unsafe extern "C" fn(bdev: *const abi::spdk_bdev) -> u32,
        fails: never,
        from: "libspdk_bdev.so.19.0",
        on: bdev, moves_ownership: false,
        dispatches: none,
    },
    /// How many blocks the bdev has.
    ///
    /// # Safety
    ///
    /// `bdev` is a bdev some descriptor holds open.
    spdk_bdev_get_num_blocks: {
        signature: unsafe extern "C" fn(bdev: *const abi::spdk_bdev) -> u64,
        fails: never,
        from: "libspdk_bdev.so.19.0",
        on: bdev, moves_ownership: false,
        dispatches: none,
    },
    /// The alignment the bdev asks of a request's buffer, in bytes: 1 for none.
    ///
    /// # Safety
    ///
    /// `bdev` is a bdev some descriptor holds open.
    spdk_bdev_get_buf_align: {
        signature: unsafe extern "C" fn(bdev: *const abi::spdk_bdev) -> usize,
        fails: never,
        from: "libspdk_bdev.so.19.0",
        on: bdev, moves_ownership: false,
        dispatches: none,
    },
    /// Whether the bdev has a volatile write cache, so that a write is durable only after a
    /// flush.
    ///
    /// # Safety
    ///
    /// `bdev` is a bdev some descriptor holds open.
    spdk_bdev_has_write_cache: {
        signature: unsafe extern "C" fn(bdev: *const abi::spdk_bdev) -> bool,
        fails: never,
        from: "libspdk_bdev.so.19.0",
        on: bdev, moves_ownership: false,
        dispatches: none,
    },
    /// Whether the bdev takes requests of that kind.
    ///
    /// # Safety
    ///
    /// `bdev` is a bdev some descriptor holds open.
    spdk_bdev_io_type_supported: {
        signature: unsafe extern "C" fn(bdev: *mut abi::spdk_bdev, io_type: abi::spdk_bdev_io_type) -> bool,
        fails: never,
        from: "libspdk_bdev.so.19.0",
        on: bdev, moves_ownership: false,
        dispatches: none,
    },
    /// Reads `num_blocks` blocks from `offset_blocks` into `buf`: it queues the request, and
    /// `cb` runs in a later poll of the thread, also where the request failed. On a failure
    /// here the callback never runs: `-EINVAL` past the bdev's end; `-ENOMEM` with no request
    /// free, which `spdk_bdev_queue_io_wait` waits out.
    ///
    /// # Safety
    ///
    /// `desc` is open and `ch` is a channel of it that the calling OS thread's current
    /// `spdk_thread` got. `buf` is valid for writes of the blocks' bytes, aligned as the bdev
    /// asks, and left alone until `cb` has run. `cb` is sound to run in a poll of that thread,
    /// does not unwind, frees its request with `spdk_bdev_free_io`, and `cb_arg` is valid
    /// until it has run.
    spdk_bdev_read_blocks: {
        signature: unsafe extern "C" fn(desc: *mut abi::spdk_bdev_desc, ch: *mut abi::spdk_io_channel, buf: *mut c_void, offset_blocks: u64, num_blocks: u64, cb: abi::spdk_bdev_io_completion_cb, cb_arg: *mut c_void) -> c_int,
        fails: { code: negated_errno }, environmental: [ENOMEM], misuse: [EINVAL],
        from: "libspdk_bdev.so.19.0",
        on: ch, moves_ownership: true, refused_writes: nothing,
        calls_back: { with: cb, context: cb_arg, times: once, runs_in: Thread },
        lends: { memory: [buf], until: calls_back, refused: handed_back },
        dispatches: Thread,
    },
    /// Writes `num_blocks` blocks at `offset_blocks` from `buf`: it queues the request, and
    /// `cb` runs in a later poll of the thread, also where the request failed. On a failure
    /// here the callback never runs: `-EBADF` on a descriptor opened for reading; `-EINVAL`
    /// past the bdev's end; `-ENOMEM` with no request free.
    ///
    /// # Safety
    ///
    /// As `spdk_bdev_read_blocks`, with `buf` valid for reads.
    spdk_bdev_write_blocks: {
        signature: unsafe extern "C" fn(desc: *mut abi::spdk_bdev_desc, ch: *mut abi::spdk_io_channel, buf: *mut c_void, offset_blocks: u64, num_blocks: u64, cb: abi::spdk_bdev_io_completion_cb, cb_arg: *mut c_void) -> c_int,
        fails: { code: negated_errno }, environmental: [ENOMEM], misuse: [EINVAL, EBADF],
        from: "libspdk_bdev.so.19.0",
        on: ch, moves_ownership: true, refused_writes: nothing,
        calls_back: { with: cb, context: cb_arg, times: once, runs_in: Thread },
        lends: { memory: [buf], until: calls_back, refused: handed_back },
        dispatches: Thread,
    },
    /// Asks the bdev to make the blocks durable: it queues the request, and `cb` runs in a
    /// later poll. What that does is the bdev's own: an NVMe bdev answers at once and sends
    /// its drive nothing unless its module's `enable_flush` option is set, which by default it
    /// is not, and the drive reports a write cache. The option is set by
    /// `bdev_nvme_set_options` in the start-up configuration only (see
    /// `spdk_subsystem_load_config`: at run time the method is skipped and the load answers 0),
    /// and the module's `spdk_bdev_nvme_get_opts` reads it back. On a failure here the callback never runs: `-ENOTSUP` from a bdev with no
    /// flush (the null and uring kinds); `-EBADF` on a descriptor opened for reading;
    /// `-EINVAL` past the bdev's end; `-ENOMEM` with no request free.
    ///
    /// # Safety
    ///
    /// As `spdk_bdev_read_blocks`, with no buffer.
    spdk_bdev_flush_blocks: {
        signature: unsafe extern "C" fn(desc: *mut abi::spdk_bdev_desc, ch: *mut abi::spdk_io_channel, offset_blocks: u64, num_blocks: u64, cb: abi::spdk_bdev_io_completion_cb, cb_arg: *mut c_void) -> c_int,
        fails: { code: negated_errno },
        environmental: [ENOMEM, ENOTSUP], misuse: [EINVAL, EBADF],
        from: "libspdk_bdev.so.19.0",
        on: ch, moves_ownership: true, refused_writes: nothing,
        calls_back: { with: cb, context: cb_arg, times: once, runs_in: Thread },
        lends: { memory: [], until: calls_back, refused: handed_back },
        dispatches: Thread,
    },
    /// Frees a finished request: what every completion callback does with the request it is
    /// given, once. Where an entry waits for a free request (`spdk_bdev_queue_io_wait`), its
    /// callback runs inside this call.
    ///
    /// # Safety
    ///
    /// `bdev_io` is the request a completion callback was given, not yet freed, and the
    /// calling OS thread's current `spdk_thread` is the one that submitted it. The channel it
    /// was submitted on has not been put: the request is given back through it, and after the
    /// put and a poll the channel's memory is gone (a `BlockQueue` frees each request itself and borrows the channel
    /// for this). The pointer is not used afterwards. A request never freed is a leak, which
    /// the bdev layer reports when it stops (its pool is one short), and not a hang.
    spdk_bdev_free_io: {
        signature: unsafe extern "C" fn(bdev_io: *mut abi::spdk_bdev_io) -> (),
        fails: never,
        from: "libspdk_bdev.so.19.0",
        on: bdev_io, moves_ownership: true, undoes: true,
        dispatches: Thread,
    },
    /// A finished request's result as an NVMe status, whatever kind of bdev it was on: the
    /// command's own word, the status type and the status code. A success is type 0, code 0.
    ///
    /// # Safety
    ///
    /// `bdev_io` is the request a completion callback was given, not yet freed. `cdw0`, `sct`
    /// and `sc` are each valid for a write.
    spdk_bdev_io_get_nvme_status: {
        signature: unsafe extern "C" fn(bdev_io: *const abi::spdk_bdev_io, cdw0: *mut u32, sct: *mut c_int, sc: *mut c_int) -> (),
        fails: never,
        from: "libspdk_bdev.so.19.0",
        on: bdev_io, moves_ownership: false,
        dispatches: none,
    },
    /// After a submit answered `-ENOMEM`: asks for the entry's callback to run once a request
    /// is free on this thread, which is inside the `spdk_bdev_free_io` that frees one.
    /// `-EINVAL` where the entry names another bdev, or where a request is in fact free, so
    /// the submit is simply made again.
    ///
    /// # Safety
    ///
    /// `ch` is a channel to `bdev` that the calling OS thread's current `spdk_thread` got.
    /// `entry` has its `bdev`, `cb_fn` and `cb_arg` set, and stays where it is, untouched,
    /// until its callback has run. The callback is sound to run wherever this thread frees a
    /// request, and does not unwind.
    spdk_bdev_queue_io_wait: {
        signature: unsafe extern "C" fn(bdev: *mut abi::spdk_bdev, ch: *mut abi::spdk_io_channel, entry: *mut abi::spdk_bdev_io_wait_entry) -> c_int,
        fails: { code: negated_errno }, misuse: [EINVAL],
        from: "libspdk_bdev.so.19.0",
        on: ch, moves_ownership: true,
        calls_back: { with: entry.cb_fn, context: entry.cb_arg, times: once, runs_in: Thread },
        lends: { memory: [entry], until: calls_back, refused: handed_back },
        dispatches: none,
    },

    // The RDMA transport's hooks, and memory domains.

    /// Sets the RDMA transport's hooks, copied: from then on the transport asks `get_ibv_pd`
    /// for the protection domain of each controller it connects, and `get_rkey` for the key
    /// of each buffer registered with the env layer, in place of allocating a domain and
    /// calling `ibv_reg_mr` itself. Where no hook is set, the transport registers every
    /// region the env layer has, in a domain of its own. `get_ibv_pd` runs inside a connect;
    /// `get_rkey` inside the connect that makes a controller's map of memory, and inside any
    /// later `spdk_mem_register` (an `spdk_dma_malloc` that grows the heap among them).
    ///
    /// # Safety
    ///
    /// Called once in the process, before any controller is probed or connected. Each hook
    /// set is sound to run inside any call of the library, on whichever thread makes it, and
    /// does not unwind; a domain `get_ibv_pd` answers outlives every controller connected
    /// with it.
    spdk_nvme_rdma_init_hooks: {
        signature: unsafe extern "C" fn(hooks: *mut abi::spdk_nvme_rdma_hooks) -> (),
        fails: never,
        from: "libspdk_nvme.so.17.0",
        on: none, moves_ownership: false,
        calls_back: { with: hooks.get_ibv_pd, times: many, runs_in: any_call },
    },
    /// The memory domains a controller's transport uses, stored in `domains`, at most
    /// `array_size` of them: how many there are, which may be more than were stored, or
    /// `-EINVAL`. Null and 0 ask only how many. A drive on the PCI bus has none; an RDMA
    /// controller has one per device it reaches, of type RDMA, whose context names the
    /// protection domain.
    ///
    /// # Safety
    ///
    /// `ctrlr` is attached, and `domains` is null or valid for a write of `array_size`
    /// pointers. A domain stored is the transport's, good until the controller is detached.
    spdk_nvme_ctrlr_get_memory_domains: {
        signature: unsafe extern "C" fn(ctrlr: *const abi::spdk_nvme_ctrlr, domains: *mut *mut abi::spdk_memory_domain, array_size: c_int) -> c_int,
        fails: { code: negated_errno }, misuse: [EINVAL],
        from: "libspdk_nvme.so.17.0",
        on: ctrlr, moves_ownership: false, refused_writes: nothing,
        dispatches: none,
    },
    /// Makes a memory domain of the kind of device `type_` names, stored through `domain`:
    /// 0, `-ENOMEM`, or `-EINVAL` for a null `domain` or a `ctx` of size 0. `ctx`, where not
    /// null, is copied, with as many bytes of its `user_ctx` as it says; `id` is copied.
    /// The domain joins the process's list, which `spdk_memory_domain_get_first` walks.
    ///
    /// # Safety
    ///
    /// `domain` is valid for a write; `ctx` is null or valid for a read of `ctx.size` bytes,
    /// and its `user_ctx` for `user_ctx_size`; `id` is null or a C string. A domain made with
    /// a null `id` makes every later lookup by name read a null name: give every domain one.
    spdk_memory_domain_create: {
        signature: unsafe extern "C" fn(domain: *mut *mut abi::spdk_memory_domain, type_: abi::spdk_dma_device_type, ctx: *mut abi::spdk_memory_domain_ctx, id: *const c_char) -> c_int,
        fails: { code: negated_errno }, environmental: [ENOMEM], misuse: [EINVAL],
        from: "libspdk_dma.so.6.0",
        on: none, moves_ownership: true, refused_writes: nothing,
    },
    /// Takes a memory domain off the process's list and frees it. Null does nothing.
    ///
    /// # Safety
    ///
    /// `domain` is null or one `spdk_memory_domain_create` made, never the system domain, and
    /// nothing uses it afterwards: no controller, bdev or accel channel holds it.
    spdk_memory_domain_destroy: {
        signature: unsafe extern "C" fn(domain: *mut abi::spdk_memory_domain) -> (),
        fails: never,
        from: "libspdk_dma.so.6.0",
        on: domain, moves_ownership: true, undoes: true,
    },
    /// The kind of device that reaches the domain's memory.
    ///
    /// # Safety
    ///
    /// `domain` is live.
    spdk_memory_domain_get_dma_device_type: {
        signature: unsafe extern "C" fn(domain: *mut abi::spdk_memory_domain) -> abi::spdk_dma_device_type,
        fails: never,
        from: "libspdk_dma.so.6.0",
        on: domain, moves_ownership: false,
    },
    /// The domain's name, a C string the domain owns, or null where it was made with none.
    /// The system domain's is `system`.
    ///
    /// # Safety
    ///
    /// `domain` is live; the name is good while it is.
    spdk_memory_domain_get_dma_device_id: {
        signature: unsafe extern "C" fn(domain: *mut abi::spdk_memory_domain) -> *const c_char,
        fails: never,
        from: "libspdk_dma.so.6.0",
        on: domain, moves_ownership: false,
    },
    /// The domain's copy of the context it was made with, or null where it was made with none.
    ///
    /// # Safety
    ///
    /// `domain` is live; the copy is good while it is.
    spdk_memory_domain_get_context: {
        signature: unsafe extern "C" fn(domain: *mut abi::spdk_memory_domain) -> *mut abi::spdk_memory_domain_ctx,
        fails: never,
        from: "libspdk_dma.so.6.0",
        on: domain, moves_ownership: false,
    },
    /// Sets the domain's translation, replacing any before: the function SPDK calls to turn an
    /// address in the domain into one another domain reaches (for an RDMA destination, with
    /// the keys). It runs inside `spdk_memory_domain_translate_data`, on that call's thread:
    /// the NVMe RDMA transport makes that call as it submits a command whose memory is in
    /// the domain.
    ///
    /// # Safety
    ///
    /// `domain` is live and one `spdk_memory_domain_create` made; `translate_cb` answers for
    /// the context every caller of the translation passes, until it is replaced or the domain
    /// destroyed.
    spdk_memory_domain_set_translation: {
        signature: unsafe extern "C" fn(domain: *mut abi::spdk_memory_domain, translate_cb: abi::spdk_memory_domain_translate_memory_cb) -> (),
        fails: never,
        from: "libspdk_dma.so.6.0",
        on: domain, moves_ownership: false,
        calls_back: { with: translate_cb, times: many, runs_in: any_call },
    },
    /// Translates `len` bytes at `addr` of `src_domain` into `dst_domain`'s space by the source
    /// domain's translation, written to `result`: 0, `-ENOTSUP` where the source has no
    /// translation, or the translation's own negated errno.
    ///
    /// # Safety
    ///
    /// Both domains are live; `src_domain_ctx` is what the source's translation reads;
    /// `dst_domain_ctx` is null or valid for a read; `result` is valid for a write and its
    /// `size` is set.
    spdk_memory_domain_translate_data: {
        signature: unsafe extern "C" fn(src_domain: *mut abi::spdk_memory_domain, src_domain_ctx: *mut c_void, dst_domain: *mut abi::spdk_memory_domain, dst_domain_ctx: *mut abi::spdk_memory_domain_translation_ctx, addr: *mut c_void, len: usize, result: *mut abi::spdk_memory_domain_translation_result) -> c_int,
        fails: { code: negated_errno }, misuse: [ENOTSUP, EINVAL],
        from: "libspdk_dma.so.6.0",
        on: src_domain, moves_ownership: false, refused_writes: nothing,
    },
    /// The process's first memory domain, the system domain where nothing came before it, or,
    /// with an `id`, the first named `id`: null for none.
    ///
    /// # Safety
    ///
    /// `id` is null or a C string; where it is not null, every domain in the process has a
    /// name. The domain answered is good until it is destroyed.
    spdk_memory_domain_get_first: {
        signature: unsafe extern "C" fn(id: *const c_char) -> *mut abi::spdk_memory_domain,
        fails: never,
        from: "libspdk_dma.so.6.0",
        on: none, moves_ownership: false,
    },
    /// The domain after `prev` in the process's list, or, with an `id`, the next named `id`:
    /// null for no more.
    ///
    /// # Safety
    ///
    /// `prev` is null or live, and stays on the list during the call; `id` as for
    /// `spdk_memory_domain_get_first`.
    spdk_memory_domain_get_next: {
        signature: unsafe extern "C" fn(prev: *mut abi::spdk_memory_domain, id: *const c_char) -> *mut abi::spdk_memory_domain,
        fails: never,
        from: "libspdk_dma.so.6.0",
        on: prev, moves_ownership: false,
    },
    /// The system domain: host memory, of type DMA, named `system`, made when the library is
    /// loaded and never destroyed.
    ///
    /// # Safety
    ///
    /// None beyond the library being loaded.
    spdk_memory_domain_get_system_domain: {
        signature: unsafe extern "C" fn() -> *mut abi::spdk_memory_domain,
        fails: never,
        from: "libspdk_dma.so.6.0",
        on: none, moves_ownership: false,
    },
}
