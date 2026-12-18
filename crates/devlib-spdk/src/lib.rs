//! SPDK, the Storage Performance Development Kit, for devlib: the library and its release
//! ([`Spdk`]), its env layer and its NVMe driver as world calls (one type and one method per C
//! function, on [`Bound`]), their C types ([`abi`]), and four owners: the env layer, started
//! once and counted ([`Env`], alone or over `devlib-dpdk`'s EAL), and [`Dma`], [`Controller`]
//! (holding a count of the env layer), [`QueuePair`] (holding a count of its controller) and a
//! controller's memory buffer mapped into the process ([`Cmb`]). For a program that goes through SPDK's block devices
//! there are also its threads, its subsystems and its bdev layer, with two owners
//! ([`BdevDesc`], [`IoChannel`]).
//!
//! A consumer declares the entries it needs as a table, and calls them as methods of what
//! `resolve` answers. An entry that says why it failed answers a negated errno ([`codes`]);
//! the others answer a null pointer, a bare -1 or all bits set, and no reason anywhere.
//!
//! One catalogue serves three transports: a drive on this machine's PCI bus, and a drive on
//! another machine over RDMA or over TCP. Which one a controller uses is in its transport id,
//! a string the program parses; nothing else in the program changes.
//!
//! ```no_run
//! use devlib::lease::Leases;
//! use devlib_spdk::{
//!     Blocks, Completion, Controller, ControllerSpec, Dma, DmaSpec, Env, QueuePair,
//!     QueuePairSpec, Within, abi,
//! };
//! use worldports_host::Host;
//!
//! #[devlib::table(library = devlib_spdk::Spdk)]
//! struct Storage {
//!     spdk_env_opts_init: _,
//!     spdk_env_init: _,
//!     spdk_env_fini: _,
//!     spdk_zmalloc: _,
//!     spdk_free: _,
//!     spdk_nvme_transport_id_parse: _,
//!     spdk_nvme_connect: _,
//!     spdk_nvme_detach: _,
//!     spdk_nvme_ctrlr_get_ns: _,
//!     spdk_nvme_ctrlr_alloc_io_qpair: _,
//!     spdk_nvme_ctrlr_free_io_qpair: _,
//!     spdk_nvme_ns_cmd_read: _,
//!     spdk_nvme_qpair_process_completions: _,
//!     spdk_nvme_ctrlr_process_admin_completions: _,
//! }
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let w = Host;
//! let s = Storage::resolve(&w)?;
//! let mut opts = abi::spdk_env_opts::sized();
//! // SAFETY: the structure is zeros with its size set.
//! unsafe { s.spdk_env_opts_init(&raw mut opts) };
//! opts.name = c"reader".as_ptr();
//! // SAFETY: the options came from `spdk_env_opts_init` and the name lives for the call; no
//! // other thread calls the library; standard input is `/dev/null`.
//! let env = unsafe { Env::init(&s, &opts) }.map_err(std::io::Error::from)?;
//!
//! let mut trid = abi::spdk_nvme_transport_id::default();
//! let at = c"trtype:TCP adrfam:IPv4 traddr:192.0.2.7 trsvcid:4420 subnqn:nqn.2016-06.io.spdk:cnode1";
//! // SAFETY: `trid` is valid for the write and `at` is a C string.
//! assert_eq!(unsafe { s.spdk_nvme_transport_id_parse(&raw mut trid, at.as_ptr()) }, 0);
//! // SAFETY: no options are given.
//! let ctrlr = unsafe { Controller::new(&s, &env, ControllerSpec { trid: &trid, opts: None }) }
//!     .map_err(std::io::Error::from)?; // the error holds the spec, which borrows `trid`
//! // SAFETY: the controller is attached.
//! let ns = unsafe { s.spdk_nvme_ctrlr_get_ns(ctrlr.as_ptr(), 1) };
//! // SAFETY: the env layer is started.
//! let block = unsafe { Dma::new(&s, DmaSpec { len: 4096, align: 4096, node: None }) }
//!     .map_err(std::io::Error::from)?;
//!
//! // What the handler leaves, declared before the pair so that it outlives it.
//! let mut read = None;
//! // What is lent to the drive lives in the pair's own table until its completion: room
//! // for 32 commands.
//! let leases = Leases::<Dma<Host>, 32, Completion>::new();
//! // SAFETY: this thread alone uses the pair, and only through this value.
//! let mut pair = unsafe {
//!     QueuePair::new(&s, QueuePairSpec { controller: &ctrlr, opts: None }, leases)
//! }
//! .map_err(std::io::Error::from)?;
//!
//! // The handler: given the buffer back, and how the command ended.
//! let mut done = |block: Dma<Host>, cpl: Completion, _: &mut Within<'_, Host, Dma<Host>, 32>| {
//!     read = Some((block, !cpl.status().is_error()));
//! };
//! // The buffer is moved in: nothing can touch it while the drive has it.
//! // SAFETY: the namespace is the controller's, and the buffer is 8 of its blocks.
//! unsafe { pair.read(&s, Blocks { ns, lba: 0, count: 8, flags: 0 }, block, &mut done) }
//!     .map_err(|refused| std::io::Error::other(refused.to_string()))?;
//! // The admin queue first: over RDMA only it learns that the far end is gone.
//! // SAFETY: the pair and the admin queue are this thread's.
//! while unsafe { pair.poll_after_admin(&s, 0, &mut done) } == 0 {}
//! let ledger = pair.close(&mut done); // gives its count of the controller back
//! assert_eq!(ledger.out, 0);
//! ctrlr.detach().map_err(std::io::Error::from)?;
//! let (block, ok) = read.expect("the command ended");
//! assert!(ok, "{:?}", &block.as_slice()[..8]);
//! # Ok(())
//! # }
//! ```
//!
//! # Completions: a handler, or a queue
//!
//! A **completion** is the driver telling the program that one command has ended. SPDK does
//! it by calling a function the submit was given (a **callback**), and it calls it inside
//! some call the program makes: a **dispatch point**. The buffer of a read is the drive's
//! from the submit until then: it is **leased**.
//!
//! [`QueuePair`] (the NVMe driver) and [`BlockQueue`] (the block-device layer) hold that
//! together. A submit takes the buffer by value and keeps it in the owner's custody table, a
//! [`Leases`](devlib::lease::Leases) the owner took at its making; the completion hands it
//! back, once. And the type says
//! when the program's code runs for a completion:
//!
//! | | [`Inline<H>`](devlib::lease::Inline), from `new` | [`Polled`](devlib::lease::Polled), from `into_polled()` |
//! |---|---|---|
//! | a completion is | a call of the handler, inside the poll (or the submit, the reconnect, the close) that found it | a value from `next()`, after the poll |
//! | the handler | is passed to each dispatch point, `&mut`; it may submit again through the `Within` it is given | there is none: no code of the program's runs inside the driver |
//! | a slot is free again | when the handler is called | when `next()` takes the completion |
//! | choose it when | latency matters most, or the completion's work is small: it is the driver's own shape and adds a few instructions to a C callback | the consumer is a loop that wants values (a stream, a state machine driven by the caller), or its code must not run inside the driver |
//!
//! ```no_run
//! # use devlib::Binds;
//! # use devlib::lease::Inline;
//! # use devlib_spdk::{Blocks, Bound, Completion, Dma, QueuePair, Within, abi};
//! # use devlib_spdk::{spdk_nvme_ns_cmd_read as Read, spdk_nvme_qpair_process_completions as Poll};
//! # unsafe fn polled<W: worldports::World, L: Binds<Read> + Binds<Poll>, H>(
//! #     s: &Bound<W, L>, pair: QueuePair<W, Dma<W>, Inline<H>, 32>, block: Dma<W>,
//! #     ns: *mut abi::spdk_nvme_ns,
//! # ) where H: FnMut(Dma<W>, Completion, &mut Within<'_, W, Dma<W>, 32>) {
//! let mut pair = pair.into_polled();
//! // SAFETY: as the inline pair's calls.
//! unsafe { pair.read(s, Blocks { ns, lba: 0, count: 8, flags: 0 }, block) }.expect("queued");
//! loop {
//!     // SAFETY: the pair is this thread's.
//!     unsafe { pair.poll(s, 0) };
//!     if let Some((block, cpl)) = pair.next() {
//!         assert!(!cpl.status().is_error(), "{:?}", &block.as_slice()[..8]);
//!         break;
//!     }
//! }
//! # }
//! ```
//!
//! A handler's panic does not cross the driver: it is caught at the callback, the owner is
//! poisoned (it refuses submits), and the panic resumes from the dispatch method once the
//! driver has returned. An owner dropped with commands out frees them without a handler and
//! counts each `abandoned` in its [`Ledger`](devlib::lease::Ledger); `close` gives them to
//! the handler. The rows themselves stay as they are, for a program that brings its own
//! `extern "C"` callbacks and its own pair.
//!
//! Everything here is `unsafe` to call, as the C functions are. Beyond each function's own
//! contract, five conditions recur:
//!
//! 1. The env layer was started by this process, in this world, and no entry is called in a
//!    forked child.
//! 2. One thread at a time uses a queue pair or an I/O channel. A controller's admin queue may be polled from
//!    any thread (the driver locks the controller for it); its callbacks then run on that
//!    thread. Over fabrics the connect, the reset and the making and freeing of a pair
//!    run their network exchange on the calling thread.
//! 3. A buffer given to a command is memory a device may be given (the env layer's, or inside
//!    a registered range), long enough, and neither touched nor freed until the command's
//!    callback has run. A timeout callback is not that callback. A local drive and RDMA enforce the
//!    rule; TCP copies and does not, and the rule holds there too.
//! 4. A callback's argument outlives its command, and the callback does not unwind: it is an
//!    `extern "C"` function, so a panic in it ends the process there, with Rust's message for a
//!    panic in a function that cannot unwind. A call that is refused or fails runs no callback.
//! 5. A namespace pointer is good until its controller is reset or detached.
//!
//! # Through SPDK's block devices
//!
//! The same bytes may go through SPDK's bdev layer instead: a bdev is a drive's namespace, a
//! file or a run of memory under one interface, made by a JSON configuration. That layer runs
//! on SPDK's own threads. An `spdk_thread` is no OS thread: it is a queue of messages and
//! pollers that runs when the program calls `spdk_thread_poll` on it, and every callback of a
//! request runs inside such a poll. The program makes the thread, makes it current on the OS
//! thread that polls it, starts the subsystems, loads its configuration, and then opens a
//! bdev ([`BdevDesc`]) and gets its thread's channel to it ([`IoChannel`]).
//!
//! ```no_run
//! use devlib_spdk::{BdevDesc, BdevDescSpec, IoChannel, IoChannelSpec, abi};
//!
//! #[devlib::table(library = devlib_spdk::Spdk)]
//! struct Blocks {
//!     spdk_thread_lib_init: _,
//!     spdk_thread_create: _,
//!     spdk_set_thread: _,
//!     spdk_thread_poll: _,
//!     spdk_subsystem_init: _,
//!     spdk_rpc_set_state: _,
//!     spdk_subsystem_load_config: _,
//!     spdk_get_thread: _,
//!     spdk_bdev_open_ext: _,
//!     spdk_bdev_close: _,
//!     spdk_bdev_get_io_channel: _,
//!     spdk_put_io_channel: _,
//!     spdk_bdev_flush_blocks: _,
//!     spdk_bdev_free_io: _,
//! }
//!
//! unsafe extern "C" fn started(rc: core::ffi::c_int, ctx: *mut core::ffi::c_void) {
//!     // SAFETY: `ctx` is the cell the call was given.
//!     unsafe { &*ctx.cast::<core::cell::Cell<Option<i32>>>() }.set(Some(rc));
//! }
//! // The bdev's events. A removal asks the program to close: the callback only notes it, and
//! // the loop that polls drops the channel and then the descriptor (an owner cannot be reached
//! // from here: the channel borrows the descriptor). Until then the removal waits.
//! unsafe extern "C" fn event(kind: abi::spdk_bdev_event_type, _: *mut abi::spdk_bdev, ctx: *mut core::ffi::c_void) {
//!     if kind == abi::spdk_bdev_event_type::REMOVE {
//!         // SAFETY: `ctx` is the cell the descriptor was opened with, which outlives it.
//!         unsafe { &*ctx.cast::<core::cell::Cell<bool>>() }.set(true);
//!     }
//! }
//! unsafe extern "C" fn flushed(io: *mut abi::spdk_bdev_io, ok: bool, ctx: *mut core::ffi::c_void) {
//!     // SAFETY: `ctx` is the cell the request was submitted with; the table is the process's.
//!     unsafe { &*ctx.cast::<core::cell::Cell<Option<bool>>>() }.set(Some(ok));
//!     if let Ok(b) = Blocks::resolve(&worldports_host::Host) {
//!         // SAFETY: the request is this callback's, freed once.
//!         unsafe { b.spdk_bdev_free_io(io) };
//!     }
//! }
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let b = Blocks::resolve(&worldports_host::Host)?;
//! // After the env layer: one spdk_thread, which this OS thread polls.
//! // SAFETY: the env layer is started and the thread library is not.
//! let thread = unsafe {
//!     assert_eq!(b.spdk_thread_lib_init(None, 0), 0);
//!     let thread = b.spdk_thread_create(c"store".as_ptr(), core::ptr::null());
//!     b.spdk_set_thread(thread);
//!     thread
//! };
//! // The subsystems, then the bdevs: each answers through a callback.
//! let answer = core::cell::Cell::new(None::<i32>);
//! let at = (&raw const answer).cast_mut().cast();
//! let mut json = br#"{"subsystems":[{"subsystem":"bdev","config":[{"method":"bdev_malloc_create",
//!     "params":{"name":"Malloc0","num_blocks":32768,"block_size":512}}]}]}"#.to_vec();
//! // SAFETY: the application's thread is current; `answer` outlives each wait.
//! unsafe {
//!     b.spdk_subsystem_init(started, at);
//!     while answer.get().is_none() {
//!         b.spdk_thread_poll(thread, 0, 0);
//!     }
//!     // Each answer is looked at: a start that failed (no memory for the pools, say) would
//!     // otherwise show up later as a bdev that is not there.
//!     assert_eq!(answer.take(), Some(0), "the subsystems start");
//!     b.spdk_rpc_set_state(abi::SPDK_RPC_RUNTIME); // without it the next call makes nothing
//!     b.spdk_subsystem_load_config(json.as_mut_ptr().cast(), json.len() as isize, started, at, true);
//!     while answer.get().is_none() {
//!         b.spdk_thread_poll(thread, 0, 0);
//!     }
//!     assert_eq!(answer.take(), Some(0), "the configuration is loaded");
//! }
//! let removed = core::cell::Cell::new(false);
//! let spec = BdevDescSpec { name: c"Malloc0", write: true, event, ctx: (&raw const removed).cast_mut().cast() };
//! // SAFETY: the thread stays current on this OS thread while the descriptor lives.
//! let desc = unsafe { BdevDesc::new(&b, spec) }.map_err(std::io::Error::from)?;
//! // SAFETY: as above, and no request outlives the channel.
//! let ch = unsafe { IoChannel::new(&b, IoChannelSpec { desc: &desc }) }
//!     .map_err(std::io::Error::from)?;
//! let done = core::cell::Cell::new(None::<bool>);
//! // SAFETY: `done` outlives the request; `flushed` frees it.
//! let queued = unsafe {
//!     b.spdk_bdev_flush_blocks(desc.as_ptr(), ch.as_ptr(), 0, 32768, flushed, (&raw const done).cast_mut().cast())
//! };
//! assert_eq!(queued, 0);
//! while done.get().is_none() && !removed.get() {
//!     // SAFETY: this OS thread alone polls the thread.
//!     unsafe { b.spdk_thread_poll(thread, 0, 0) };
//! }
//! // At the end, and as soon as the bdev is being removed: the channel, then the descriptor.
//! drop(ch); // before the descriptor: the channel borrows it
//! drop(desc);
//! # Ok(())
//! # }
//! ```
//!
//! The example leaves the env layer's start out, and its memory matters: with the bdev
//! layer's default pools, an env layer given 256 MiB fails the start (`spdk_subsystem_init`
//! answers an error: no memory for the request pool), and one given 3 GiB runs the example
//! as written. A smaller program sets the pools' sizes (`bdev_set_options`,
//! `iobuf_set_options`) in a text loaded before `spdk_subsystem_init`, which is also where a
//! module's options go (`spdk_subsystem_load_config` says why).
//!
//! No owner ends a thread or the subsystems: each ends by a call, then polls until it is
//! done, which a drop cannot run. The program writes those ends: `spdk_subsystem_fini` and
//! polls; `spdk_thread_exit`, polls until `spdk_thread_is_exited`, `spdk_thread_destroy`;
//! `spdk_thread_lib_fini`. **Every [`BdevDesc`], [`IoChannel`] and [`BlockQueue`] is dropped
//! before `spdk_subsystem_fini`**, so a value that lives to the end of a scope is declared
//! after the thread is made and dropped by hand before the ends: `spdk_subsystem_fini` does
//! not finish while a descriptor is open, and an owner dropped after its thread is gone ends
//! the process (SPDK aborts: "not an SPDK thread"). No type holds that order.
//!
//! # What does not compile
//!
//! | Misuse | Error |
//! |---|---|
//! | an owner copied (`buf.clone()`) | `E0599`: one value, one buffer or pair (an [`Env`], a [`Controller`], a [`BdevDesc`] or an [`IoChannel`] clones: a clone is a count) |
//! | a [`QueuePair`] sent to another thread | `E0277`: one thread uses a pair |
//! | a [`BdevDesc`] or an [`IoChannel`] sent to another thread | `E0277`: each belongs to the thread that made it |
//! | a [`QueuePair`] dropped while one of its dispatch points runs (a poll, a submit, a reconnect) | `E0505`: each borrows the pair mutably, so no handler it runs can own it |
//! | a buffer used after it was lent to a submit | `E0382`: the submit took it; the completion hands it back |
//! | `next()` on an inline pair | `E0599`: the shape is in the type; `into_polled()` asks for the queue |
//! | a reference to a field of the controller's identify answer | `E0793`: the answer is packed, as the drive sends it; copy the field |
//!
//! ```compile_fail,E0599
//! fn two<W: worldports::World>(buf: devlib_spdk::Dma<W>) {
//!     let _ = (buf.clone(), buf);
//! }
//! ```
//!
//! A controller dropped while a pair of it lives compiles: the pair holds a count, so the
//! detach comes when the pair is freed. An explicit [`detach`](Controller::detach) meanwhile
//! is refused `EBUSY` and hands the controller back.
//!
//! ```
//! use devlib::lease::Polled;
//! use devlib_spdk::{Controller, QueuePair};
//! fn any_order<W: worldports::World>(
//!     ctrlr: Controller<W>,
//!     make: impl Fn(&Controller<W>) -> QueuePair<W, u32, Polled, 8>,
//! ) {
//!     let pair = make(&ctrlr);
//!     drop(ctrlr); // the pair's count keeps it attached
//!     drop(pair); // the pair is freed, then the controller detached
//! }
//! ```
//!
//! ```compile_fail,E0277
//! use devlib::lease::Polled;
//! fn sent<W: worldports::World + Send + Sync + 'static>(
//!     pair: devlib_spdk::QueuePair<W, u32, Polled, 8>,
//! ) {
//!     std::thread::spawn(move || drop(pair));
//! }
//! ```
//!
//! ```compile_fail,E0505
//! use devlib::Binds;
//! use devlib::lease::Polled;
//! use devlib_spdk::{Bound, QueuePair, spdk_nvme_qpair_process_completions as Poll};
//! fn dropped_while_polled<W: worldports::World, T: Binds<Poll>>(
//!     lib: &Bound<W, T>,
//!     mut pair: QueuePair<W, u32, Polled, 8>,
//! ) {
//!     let polled = &mut pair;
//!     drop(pair); // refused: the poll below still borrows it
//!     // SAFETY: never compiled.
//!     unsafe { polled.poll(lib, 0) };
//! }
//! ```
//!
//! ```compile_fail,E0382
//! use devlib::Binds;
//! use devlib::lease::Polled;
//! use devlib_spdk::{Blocks, Bound, Dma, QueuePair, spdk_nvme_ns_cmd_read as Read};
//! fn used_while_lent<W: worldports::World, T: Binds<Read>>(
//!     lib: &Bound<W, T>,
//!     mut pair: QueuePair<W, Dma<W>, Polled, 8>,
//!     at: Blocks,
//!     block: Dma<W>,
//! ) {
//!     // SAFETY: never compiled.
//!     let _ = unsafe { pair.read(lib, at, block) };
//!     let _ = block.as_slice(); // refused: the submit took the buffer
//! }
//! ```
//!
//! ```compile_fail,E0599
//! use devlib::lease::Inline;
//! use devlib_spdk::{Completion, Dma, QueuePair, Within};
//! fn taken_from_an_inline_pair<W, H>(mut pair: QueuePair<W, Dma<W>, Inline<H>, 8>)
//! where
//!     W: worldports::World,
//!     H: FnMut(Dma<W>, Completion, &mut Within<'_, W, Dma<W>, 8>),
//! {
//!     let _ = pair.next(); // refused: an inline pair's completions go to its handler
//! }
//! ```
//!
//! ```compile_fail,E0277
//! fn sent<W: worldports::World + Send + Sync + 'static>(ch: devlib_spdk::IoChannel<W>) {
//!     std::thread::spawn(move || drop(ch));
//! }
//! ```
//!
//! ```compile_fail,E0793
//! fn borrowed(data: &devlib_spdk::abi::spdk_nvme_ctrlr_data) -> &u32 {
//!     &data.nn // refused: copy it, `let namespaces = data.nn;`
//! }
//! ```
//!
//! A block queue cannot be moved into its own handler, to be dropped inside a callback.
//!
//! ```compile_fail,E0308
//! use devlib::Binds;
//! use devlib::lease::Leases;
//! use devlib_spdk::{BlockQueue, Bound, Dma, WithinThread};
//! fn main() {}
//! #[allow(dead_code)]
//! fn case<W: worldports::World, L>(lib: &Bound<W, L>, thread: core::ptr::NonNull<devlib_spdk::abi::spdk_thread>, store: Leases<Dma<W>, 8, bool>)
//! where
//!     L: Binds<devlib_spdk::spdk_bdev_free_io> + Binds<devlib_spdk::spdk_thread_poll>,
//! {
//!     let mut holder = None;
//!     let mut handler = |_: Dma<W>, _: bool, _: &mut WithinThread<'_, W, Dma<W>, 8>| drop(holder.take());
//!     // SAFETY: never compiled.
//!     let mut queue = unsafe { BlockQueue::new(lib, thread, store) };
//!     // SAFETY: never compiled.
//!     let _ = unsafe { queue.poll(lib, 0, &mut handler) };
//!     holder = Some(queue);
//! }
//! ```
//!
//! # A far end that stops answering
//!
//! Over RDMA, poll the admin queue before a pair, every time, and never poll a pair again once
//! an admin poll has answered below 0: [`QueuePair::poll_after_admin`] is that order. Only the
//! admin poll learns that the far end is gone, and in SPDK 26.01 a poll of an I/O pair that
//! reaps a command the card gave up on may crash the process. [`QueuePair`] says exactly what
//! is safe, and that a short window remains which nothing outside the driver can close.
//!
//! # Where the files are found
//!
//! SPDK's files load only together, so they are opened as one set, and the loader looks for
//! a set's files in its cache (`ldconfig`) and in `LD_LIBRARY_PATH`: not through the
//! program's `RUNPATH`. An SPDK installed under a prefix of its own is found once that
//! prefix's `lib` is in one of the two. Where a file is found nowhere, [`status`] names it.
//!
//! # Platform
//!
//! x86-64 Linux only: the types of [`abi`] are laid out as SPDK 26.01's headers lay them out
//! there, which the crate's tests check against the installed headers. Building for another
//! target is a compile error, until its layouts are checked the same way.

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!(
    "devlib-spdk speaks SPDK's ABI as x86-64 Linux lays it out: another target needs its own layouts checked first"
);

pub mod abi;
mod bdev_desc;
mod block_queue;
mod catalogue;
mod cmb;
pub mod codes;
mod controller;
mod dma;
mod env;
mod error;
mod huge;
mod io_channel;
mod library;
mod memory_domain;
mod payload;
mod pcie;
mod queue_pair;
mod registration;
mod resets;

pub use bdev_desc::{BdevDesc, BdevDescSpec};
pub use block_queue::{BlockQueue, WithinThread};
pub use catalogue::{
    Always, Bound, Labelled, spdk_bdev_close, spdk_bdev_desc_get_bdev, spdk_bdev_flush_blocks,
    spdk_bdev_free_io, spdk_bdev_get_block_size, spdk_bdev_get_buf_align, spdk_bdev_get_io_channel,
    spdk_bdev_get_num_blocks, spdk_bdev_has_write_cache, spdk_bdev_io_get_nvme_status,
    spdk_bdev_io_type_supported, spdk_bdev_open_ext, spdk_bdev_queue_io_wait,
    spdk_bdev_read_blocks, spdk_bdev_write_blocks, spdk_env_dpdk_external_init,
    spdk_env_dpdk_post_fini, spdk_env_dpdk_post_init, spdk_env_fini, spdk_env_init,
    spdk_env_opts_init, spdk_free, spdk_get_thread, spdk_iommu_is_enabled, spdk_mem_register,
    spdk_mem_unregister, spdk_memory_domain_create, spdk_memory_domain_destroy,
    spdk_memory_domain_get_context, spdk_memory_domain_get_dma_device_id,
    spdk_memory_domain_get_dma_device_type, spdk_memory_domain_get_first,
    spdk_memory_domain_get_next, spdk_memory_domain_get_system_domain,
    spdk_memory_domain_set_translation, spdk_memory_domain_translate_data, spdk_nvme_connect,
    spdk_nvme_ctrlr_alloc_io_qpair, spdk_nvme_ctrlr_cmd_admin_raw, spdk_nvme_ctrlr_disconnect,
    spdk_nvme_ctrlr_free_io_qpair, spdk_nvme_ctrlr_get_admin_qp_failure_reason,
    spdk_nvme_ctrlr_get_data, spdk_nvme_ctrlr_get_default_ctrlr_opts,
    spdk_nvme_ctrlr_get_default_io_qpair_opts, spdk_nvme_ctrlr_get_first_active_ns,
    spdk_nvme_ctrlr_get_memory_domains, spdk_nvme_ctrlr_get_next_active_ns, spdk_nvme_ctrlr_get_ns,
    spdk_nvme_ctrlr_is_failed, spdk_nvme_ctrlr_map_cmb, spdk_nvme_ctrlr_process_admin_completions,
    spdk_nvme_ctrlr_reconnect_io_qpair, spdk_nvme_ctrlr_register_timeout_callback,
    spdk_nvme_ctrlr_reserve_cmb, spdk_nvme_ctrlr_reset, spdk_nvme_ctrlr_unmap_cmb,
    spdk_nvme_detach, spdk_nvme_detach_async, spdk_nvme_detach_poll_async, spdk_nvme_ns_cmd_flush,
    spdk_nvme_ns_cmd_read, spdk_nvme_ns_cmd_read_ext, spdk_nvme_ns_cmd_write,
    spdk_nvme_ns_cmd_write_ext, spdk_nvme_ns_get_data, spdk_nvme_ns_get_flags, spdk_nvme_ns_get_id,
    spdk_nvme_ns_get_max_io_xfer_size, spdk_nvme_ns_get_num_sectors, spdk_nvme_ns_get_sector_size,
    spdk_nvme_probe, spdk_nvme_qpair_get_failure_reason, spdk_nvme_qpair_get_id,
    spdk_nvme_qpair_get_num_outstanding_reqs, spdk_nvme_qpair_process_completions,
    spdk_nvme_rdma_init_hooks, spdk_nvme_transport_id_parse, spdk_pci_addr_parse,
    spdk_put_io_channel, spdk_rpc_set_state, spdk_set_thread, spdk_subsystem_fini,
    spdk_subsystem_init, spdk_subsystem_load_config, spdk_thread_create, spdk_thread_destroy,
    spdk_thread_exit, spdk_thread_is_exited, spdk_thread_lib_fini, spdk_thread_lib_init,
    spdk_thread_poll, spdk_thread_send_msg, spdk_vtophys, spdk_zmalloc,
};
pub use cmb::Cmb;
pub use controller::{AttachError, Controller, ControllerSpec};
pub use dma::{Dma, DmaSpec};
pub use env::Env;
pub use error::{CreateError, DestroyError};
pub use io_channel::{IoChannel, IoChannelSpec};
pub use library::{Spdk, status};
pub use memory_domain::{DomainRows, MemoryDomain, RdmaDomain, Translate, Translation};
pub use payload::{Blocks, IoBuffer, Span, Tagged};
pub use queue_pair::{Answered, Completion, DrainRows, Drained, QueuePair, QueuePairSpec, Within};
pub use registration::{GRANULE, RegisterError, Registration, RegistrationSpec};
