//! The second part of the catalogue: queue pairs and their commands, and a controller's
//! failure, reset and timeouts. The macro here hands its rows on to `driver.rs`'s, before
//! the rows it is given.

/// Writes the family's catalogue: `driver.rs`'s rows, the rows below, then the rows given.
macro_rules! commands_with {
    ($($rest:tt)*) => {
        catalogue_with! {
            // Queue pairs and commands.

            /// Fills a queue pair's options with the controller's defaults, and stores `opts_size` in them.
            ///
            /// # Safety
            ///
            /// `ctrlr` is attached and `opts` is valid for a write of `opts_size` bytes.
            spdk_nvme_ctrlr_get_default_io_qpair_opts: {
                signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr, opts: *mut abi::spdk_nvme_io_qpair_opts, opts_size: usize) -> (),
                fails: never,
                from: "libspdk_nvme.so.17.0",
                on: ctrlr, moves_ownership: false,
                dispatches: none,
            },
            /// Makes an I/O queue pair. Over fabrics each pair is a connection of its own, made on the
            /// calling thread, which waits for it; on a drive it is one admin command.
            ///
            /// # Safety
            ///
            /// `ctrlr` is attached. `opts` is null, or options of `opts_size` bytes from
            /// `spdk_nvme_ctrlr_get_default_io_qpair_opts`. One thread at a time uses the pair, and it is
            /// freed once, before the controller is detached.
            spdk_nvme_ctrlr_alloc_io_qpair: {
                signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr, opts: *const abi::spdk_nvme_io_qpair_opts, opts_size: usize) -> *mut abi::spdk_nvme_qpair,
                fails: { sentinel: NULL, code: none }, environmental: [FAILED],
                from: "libspdk_nvme.so.17.0",
                on: ctrlr, moves_ownership: true, may_wait: true,
                dispatches: none,
            },
            /// Frees a queue pair; it answers 0, always. Before it returns it runs the callback of every
            /// command still out, with the status "aborted, queue deleted". Over RDMA it waits for the
            /// connection to close.
            ///
            /// Called inside a callback that a poll of the same pair is running, it frees nothing yet and
            /// runs no callback: it answers 0, and the pair is freed, and the callbacks of the commands
            /// still out run, when that poll returns.
            ///
            /// # Safety
            ///
            /// `qpair` came from `spdk_nvme_ctrlr_alloc_io_qpair` and is not used again. The callbacks of
            /// the commands still out are sound to run now, on this thread; where the call is made inside
            /// a callback of the pair's own poll, they are sound to run until that poll returns, and the
            /// controller stays attached until then. It is not made inside a callback of the pair that
            /// anything else runs (a submit or a reconnect after a reset or a failure, or the parts of a
            /// poll outside the transport's): there the driver does not put it off, and the pair is freed
            /// under the call that is running its callbacks.
            spdk_nvme_ctrlr_free_io_qpair: {
                signature: unsafe extern "C" fn(qpair: *mut abi::spdk_nvme_qpair) -> c_int,
                fails: never,
                from: "libspdk_nvme.so.17.0",
                on: qpair, moves_ownership: true, undoes: true, may_wait: true,
                dispatches: QueuePair,
            },
            /// Reads `lba_count` blocks from `lba` into `payload`: it queues the command, and `cb_fn` runs in a later
            /// poll of the pair, or inside a later submit, reconnect or free of it (after a reset or a
            /// transport failure the driver ends the commands that were out wherever it next looks at the pair). On a failure the callback never runs and nothing is written.
            ///
            /// `-ENOMEM`: the pair holds as many requests as it may. `-ENXIO`: the pair has failed. A
            /// buffer the transport cannot use is answered by transport: `-EFAULT` on a drive, a bare -1
            /// over RDMA, and over TCP, which copies, it works.
            ///
            /// # Safety
            ///
            /// `ns` is a namespace of the pair's controller, not reset since. `payload` is memory a device may be given (the env layer's, or
            /// inside a registered range), `lba_count` blocks long, and is neither touched nor freed until
            /// `cb_fn` has run; a timeout callback is not that. `cb_fn` is sound to run
            /// on the thread that polls or frees the pair, and does not unwind: a panic in it ends the
            /// process. `cb_arg` is valid until `cb_fn` has run. One thread at a time uses the pair. No
            /// callback this call runs (those of the commands that were out, after a reset or a failure)
            /// frees the pair. `QueuePair::read`, `write` and `flush` are this row with the buffer lent
            /// and that held by the borrow. Do not
            /// go on submitting to a far end that has stopped answering: poll the admin queue, and stop
            /// when it or the pair answers `-ENXIO`.
            spdk_nvme_ns_cmd_read: {
                signature: unsafe extern "C" fn(ns: *mut abi::spdk_nvme_ns, qpair: *mut abi::spdk_nvme_qpair, payload: *mut c_void, lba: u64, lba_count: u32, cb_fn: abi::spdk_nvme_cmd_cb, cb_arg: *mut c_void, io_flags: u32) -> c_int,
                fails: { sentinel: -1, code: negated_errno },
                environmental: [ENOMEM, ENXIO], misuse: [EINVAL, EFAULT, FAILED],
                from: "libspdk_nvme.so.17.0",
                on: qpair, moves_ownership: true, refused_writes: nothing,
                calls_back: { with: cb_fn, context: cb_arg, times: once, runs_in: QueuePair },
                lends: { memory: [payload], until: calls_back, refused: handed_back },
                dispatches: QueuePair,
            },
            /// Writes `lba_count` blocks at `lba` from `payload`: it queues the command, and `cb_fn` runs in a later
            /// poll of the pair, or inside a later submit, reconnect or free of it (after a reset or a
            /// transport failure the driver ends the commands that were out wherever it next looks at the pair). On a failure the callback never runs and nothing is written.
            ///
            /// `-ENOMEM`: the pair holds as many requests as it may. `-ENXIO`: the pair has failed. A
            /// buffer the transport cannot use is answered by transport: `-EFAULT` on a drive, a bare -1
            /// over RDMA, and over TCP, which copies, it works.
            ///
            /// # Safety
            ///
            /// `ns` is a namespace of the pair's controller, not reset since. `payload` is memory a device may be given (the env layer's, or
            /// inside a registered range), `lba_count` blocks long, and is neither touched nor freed until
            /// `cb_fn` has run; a timeout callback is not that. `cb_fn` is sound to run
            /// on the thread that polls or frees the pair, and does not unwind: a panic in it ends the
            /// process. `cb_arg` is valid until `cb_fn` has run. One thread at a time uses the pair. No
            /// callback this call runs (those of the commands that were out, after a reset or a failure)
            /// frees the pair. `QueuePair::read`, `write` and `flush` are this row with the buffer lent
            /// and that held by the borrow. Do not
            /// go on submitting to a far end that has stopped answering: poll the admin queue, and stop
            /// when it or the pair answers `-ENXIO`.
            spdk_nvme_ns_cmd_write: {
                signature: unsafe extern "C" fn(ns: *mut abi::spdk_nvme_ns, qpair: *mut abi::spdk_nvme_qpair, payload: *mut c_void, lba: u64, lba_count: u32, cb_fn: abi::spdk_nvme_cmd_cb, cb_arg: *mut c_void, io_flags: u32) -> c_int,
                fails: { sentinel: -1, code: negated_errno },
                environmental: [ENOMEM, ENXIO], misuse: [EINVAL, EFAULT, FAILED],
                from: "libspdk_nvme.so.17.0",
                on: qpair, moves_ownership: true, refused_writes: nothing,
                calls_back: { with: cb_fn, context: cb_arg, times: once, runs_in: QueuePair },
                lends: { memory: [payload], until: calls_back, refused: handed_back },
                dispatches: QueuePair,
            },
            /// Reads as `spdk_nvme_ns_cmd_read`, with `opts`: where `opts.memory_domain` is set, a
            /// fabric's transport asks that domain for the buffer's translation in place of its own
            /// registration of the memory: RDMA when it posts the command (the address and keys it
            /// posts with), TCP when the data has come (an address in this process).
            ///
            /// Over TCP a read whose domain refuses the translation never ends: `cb_fn` is not
            /// called, and the pair's polls answer 0 and complete nothing more, until the pair is
            /// freed. A drive on the PCI bus ignores the domain, without a word, and reads into
            /// `payload` as it stands.
            ///
            /// # Safety
            ///
            /// As `spdk_nvme_ns_cmd_read`'s. `opts` has its `size` set; SPDK keeps the pointer, so
            /// `opts`, and the domain and context it names, stay valid and unchanged until `cb_fn`
            /// has run. The translation the domain answers names memory the device may write
            /// until then (the domain's `Translate` contract).
            spdk_nvme_ns_cmd_read_ext: {
                signature: unsafe extern "C" fn(ns: *mut abi::spdk_nvme_ns, qpair: *mut abi::spdk_nvme_qpair, payload: *mut c_void, lba: u64, lba_count: u32, cb_fn: abi::spdk_nvme_cmd_cb, cb_arg: *mut c_void, opts: *mut abi::spdk_nvme_ns_cmd_ext_io_opts) -> c_int,
                fails: { sentinel: -1, code: negated_errno },
                environmental: [ENOMEM, ENXIO], misuse: [EINVAL, EFAULT, FAILED],
                from: "libspdk_nvme.so.17.0",
                on: qpair, moves_ownership: true, refused_writes: nothing,
                calls_back: { with: cb_fn, context: cb_arg, times: once, runs_in: QueuePair },
                lends: { memory: [payload], until: calls_back, refused: handed_back },
                dispatches: QueuePair,
            },
            /// Writes as `spdk_nvme_ns_cmd_write`, with `opts` as `spdk_nvme_ns_cmd_read_ext`'s.
            ///
            /// # Safety
            ///
            /// As `spdk_nvme_ns_cmd_write`'s and `spdk_nvme_ns_cmd_read_ext`'s.
            spdk_nvme_ns_cmd_write_ext: {
                signature: unsafe extern "C" fn(ns: *mut abi::spdk_nvme_ns, qpair: *mut abi::spdk_nvme_qpair, payload: *mut c_void, lba: u64, lba_count: u32, cb_fn: abi::spdk_nvme_cmd_cb, cb_arg: *mut c_void, opts: *mut abi::spdk_nvme_ns_cmd_ext_io_opts) -> c_int,
                fails: { sentinel: -1, code: negated_errno },
                environmental: [ENOMEM, ENXIO], misuse: [EINVAL, EFAULT, FAILED],
                from: "libspdk_nvme.so.17.0",
                on: qpair, moves_ownership: true, refused_writes: nothing,
                calls_back: { with: cb_fn, context: cb_arg, times: once, runs_in: QueuePair },
                lends: { memory: [payload], until: calls_back, refused: handed_back },
                dispatches: QueuePair,
            },
            /// Asks the drive to put what it holds in a volatile cache on the medium. On a failure the
            /// callback never runs.
            ///
            /// # Safety
            ///
            /// `ns` is a namespace of the pair's controller, not reset since. `cb_fn` is sound to run
            /// on the thread that polls or frees the pair, and does not unwind: a panic in it ends the
            /// process. `cb_arg` is valid until `cb_fn` has run. One thread at a time uses the pair. No
            /// callback this call runs (those of the commands that were out, after a reset or a failure)
            /// frees the pair. `QueuePair::read`, `write` and `flush` are this row with the buffer lent
            /// and that held by the borrow. Do not
            /// go on submitting to a far end that has stopped answering: poll the admin queue, and stop
            /// when it or the pair answers `-ENXIO`.
            spdk_nvme_ns_cmd_flush: {
                signature: unsafe extern "C" fn(ns: *mut abi::spdk_nvme_ns, qpair: *mut abi::spdk_nvme_qpair, cb_fn: abi::spdk_nvme_cmd_cb, cb_arg: *mut c_void) -> c_int,
                fails: { code: negated_errno }, environmental: [ENOMEM, ENXIO],
                from: "libspdk_nvme.so.17.0",
                on: qpair, moves_ownership: true, refused_writes: nothing,
                calls_back: { with: cb_fn, context: cb_arg, times: once, runs_in: QueuePair },
                lends: { memory: [], until: calls_back, refused: handed_back },
                dispatches: QueuePair,
            },
            /// Runs the callbacks of the pair's commands that have ended: how many, 0 for none, or `-ENXIO`
            /// when the pair has failed. `max_completions` 0 is "all there are".
            ///
            /// Over TCP this poll notices a far end that is gone, and aborts the commands out. Over RDMA it
            /// goes on answering 0: the end of a connection is an event of the controller, which only
            /// `spdk_nvme_ctrlr_process_admin_completions` reads. So over RDMA poll the admin queue first,
            /// every time, and never this after an admin poll below 0: in SPDK 26.01 this poll, reaping a
            /// command the card gave up on, uses memory it has just freed. A refused poll runs no callback.
            ///
            /// # Safety
            ///
            /// `qpair` is a live pair, used by this thread alone during the call. The callbacks of its
            /// commands are sound to run now. A callback may free the pair with
            /// `spdk_nvme_ctrlr_free_io_qpair`, which is then put off until this call returns; it does not
            /// detach the controller, and does not drop a `QueuePair` that owns the pair.
            spdk_nvme_qpair_process_completions: {
                signature: unsafe extern "C" fn(qpair: *mut abi::spdk_nvme_qpair, max_completions: u32) -> i32,
                fails: { code: negated_errno }, environmental: [ENXIO],
                from: "libspdk_nvme.so.17.0",
                on: qpair, moves_ownership: true, poll: { empty: 0 },
                // The controller's too: each transport checks the pair's commands for a
                // timeout inside this poll, and calls the process's timeout callback.
                dispatches: [QueuePair, Controller],
            },
            /// Runs the callbacks of the controller's admin commands that have ended, sends a keep-alive
            /// when one is due, and reads the controller's events: how many completions, 0 for none, or
            /// `-ENXIO` when the controller has failed. Over fabrics this is the poll that learns the far
            /// end is gone; a program that never calls it never learns that over RDMA.
            ///
            /// # Safety
            ///
            /// `ctrlr` is attached. Any thread may call it: the driver locks the controller for the call.
            /// The callbacks of its admin commands, and a timeout callback, may run during the call, on the
            /// calling thread, and are sound to run there.
            spdk_nvme_ctrlr_process_admin_completions: {
                signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr) -> i32,
                fails: { code: negated_errno }, environmental: [ENXIO],
                from: "libspdk_nvme.so.17.0",
                on: ctrlr, moves_ownership: true, poll: { empty: 0 },
                dispatches: [Controller, QueuePair],
            },

            /// Sends an admin command as written: the driver fills in only its identifier. The
            /// callback runs inside a later `spdk_nvme_ctrlr_process_admin_completions`, once.
            /// 0, or a negated errno: `-ENOMEM` with no request free, `-ENXIO` for a failed
            /// controller.
            ///
            /// # Safety
            ///
            /// `ctrlr` is attached; `cmd` is a command the controller may run now (a Delete
            /// SQ names an I/O queue whose pair is not used meanwhile); `buf` is null with
            /// `len` 0, or DMA memory of `len` bytes kept until the callback has run;
            /// `cb_arg` is valid until then.
            spdk_nvme_ctrlr_cmd_admin_raw: {
                signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr, cmd: *mut abi::spdk_nvme_cmd, buf: *mut c_void, len: u32, cb_fn: abi::spdk_nvme_cmd_cb, cb_arg: *mut c_void) -> c_int,
                fails: { code: negated_errno }, environmental: [ENOMEM, ENXIO],
                from: "libspdk_nvme.so.17.0",
                on: ctrlr, moves_ownership: true, refused_writes: nothing,
                calls_back: { with: cb_fn, context: cb_arg, times: once, runs_in: Controller },
                lends: { memory: [buf], until: calls_back, refused: handed_back },
                dispatches: none,
            },
            /// The pair's queue identifier: the number a Delete SQ or Delete CQ names it by.
            ///
            /// # Safety
            ///
            /// `qpair` is a live pair.
            spdk_nvme_qpair_get_id: {
                signature: unsafe extern "C" fn(qpair: *mut abi::spdk_nvme_qpair) -> u16,
                fails: never,
                from: "libspdk_nvme.so.17.0",
                on: qpair, moves_ownership: false,
                dispatches: none,
            },

            // Failure, reset and timeouts.

            /// Resets the controller and waits until it is ready again, and ask for each namespace again
            /// after it. Over a fabric every I/O pair is marked failed: poll each pair once, then
            /// reconnect it. On the PCI bus the reset makes this process's pairs anew itself: the next
            /// poll of a pair, or the next submit on it, whichever comes first, ends each command that was
            /// out as aborted, inside that call, and the pair is used as before. Over TCP too a submit made
            /// before the pair's poll runs the callbacks of the commands that were out, and answers `-ENXIO`.
            ///
            /// Over TCP SPDK also forgets which queue numbers the pairs it had still hold: a pair made
            /// after the reset is given a number in use, the target refuses it, and
            /// `spdk_nvme_ctrlr_alloc_io_qpair` answers null until those pairs are freed.
            ///
            /// A bare -1: the controller did not come back. It is then marked failed and not lost: a later
            /// reset may bring it back.
            ///
            /// It can end the commands of every I/O pair of the controller: make it inside each pair's
            /// `during`, nested, so that every pair's door is open for it.
            ///
            /// # Safety
            ///
            /// `ctrlr` is attached, and no other thread uses it or a pair of it during the call.
            spdk_nvme_ctrlr_reset: {
                signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr) -> c_int,
                fails: { sentinel: -1, code: negated_errno }, environmental: [ENXIO], observed: [FAILED],
                from: "libspdk_nvme.so.17.0",
                on: ctrlr, moves_ownership: true, may_wait: true,
                dispatches: [Controller, QueuePair],
            },
            /// The first step of a reset made in steps, as SPDK's bdev layer makes one: disconnects the
            /// admin queue, and marks its failure reason `LOCAL` until it connects again. The controller
            /// is not marked failed, and its I/O pairs are left as they are. `-EBUSY`: a reset is under
            /// way; `-ENXIO`: the controller was removed.
            ///
            /// SPDK's own reset then polls `spdk_nvme_ctrlr_process_admin_completions` until it answers
            /// `-ENXIO` (the disconnect is done), then calls `spdk_nvme_ctrlr_reconnect_async` and
            /// `spdk_nvme_ctrlr_reconnect_poll_async`, which this catalogue does not offer: a
            /// controller disconnected here is detached (dropped), not connected again. A raw
            /// `spdk_nvme_ctrlr_reset` of it answers 0 and does nothing.
            ///
            /// # Safety
            ///
            /// `ctrlr` is attached, and no other thread uses it or a pair of it during the call.
            /// Until the controller is connected again or dropped, the only safe calls of this crate
            /// on it are `Controller::rdma_domain`, which answers `None`, and the drop
            /// (`Controller::as_ptr`).
            spdk_nvme_ctrlr_disconnect: {
                signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr) -> c_int,
                fails: { code: negated_errno }, environmental: [EBUSY, ENXIO],
                from: "libspdk_nvme.so.17.0",
                on: ctrlr, moves_ownership: true,
                dispatches: [Controller],
            },
            /// Why the controller's admin queue is disconnected: `NONE` while it is connected (or
            /// connecting again), `LOCAL` after a disconnect made by this side.
            ///
            /// # Safety
            ///
            /// `ctrlr` is attached.
            spdk_nvme_ctrlr_get_admin_qp_failure_reason: {
                signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr) -> abi::spdk_nvme_qp_failure_reason,
                fails: never,
                from: "libspdk_nvme.so.17.0",
                on: ctrlr, moves_ownership: false,
                dispatches: none,
            },
            /// Connects a disconnected pair again. `-EAGAIN`: not yet, call again. `-ENXIO`: the controller
            /// is marked failed. `-ENODEV`: it was removed.
            ///
            /// It answers 0 and does nothing for a pair that has not yet noticed it was disconnected, which
            /// is the state a reset leaves: poll the pair once first.
            ///
            /// # Safety
            ///
            /// `qpair` is a live pair, used by this thread alone during the call. A connect that fails ends
            /// the commands still queued on the pair, inside this call: their callbacks are sound to run
            /// now, and none frees the pair (`QueuePair::reconnect` holds that).
            spdk_nvme_ctrlr_reconnect_io_qpair: {
                signature: unsafe extern "C" fn(qpair: *mut abi::spdk_nvme_qpair) -> c_int,
                fails: { code: negated_errno }, environmental: [EAGAIN, ENODEV, ENXIO],
                from: "libspdk_nvme.so.17.0",
                on: qpair, moves_ownership: true, may_wait: true,
                dispatches: QueuePair,
            },
            /// Whether the controller is marked failed.
            ///
            /// # Safety
            ///
            /// `ctrlr` is attached.
            spdk_nvme_ctrlr_is_failed: {
                signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr) -> bool,
                fails: never,
                from: "libspdk_nvme.so.17.0",
                on: ctrlr, moves_ownership: false,
                dispatches: none,
            },
            /// Why the pair failed, for a log: which value a dead far end leaves depends on the transport.
            ///
            /// # Safety
            ///
            /// `qpair` is a live pair.
            spdk_nvme_qpair_get_failure_reason: {
                signature: unsafe extern "C" fn(qpair: *mut abi::spdk_nvme_qpair) -> abi::spdk_nvme_qp_failure_reason,
                fails: never,
                from: "libspdk_nvme.so.17.0",
                on: qpair, moves_ownership: false,
                dispatches: none,
            },
            /// Has `cb_fn` told of each command that has been out longer than a limit, in microseconds, for
            /// I/O and for admin commands. It runs inside a poll, of the admin queue for an admin command
            /// and of the command's own I/O pair for the rest (it is then given that pair), and the poll
            /// may then answer 0. The command is
            /// still out: its own callback has not run and its buffer is still the drive's. A null `cb_fn`
            /// turns it off.
            ///
            /// # Safety
            ///
            /// `ctrlr` is attached. `cb_fn` is sound to run on a polling thread, does not unwind, and
            /// `cb_arg` is valid until the controller is detached or another callback is registered.
            spdk_nvme_ctrlr_register_timeout_callback: {
                signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr, timeout_io_us: u64, timeout_admin_us: u64, cb_fn: Option<abi::spdk_nvme_timeout_cb>, cb_arg: *mut c_void) -> (),
                fails: never,
                from: "libspdk_nvme.so.17.0",
                on: ctrlr, moves_ownership: true,
                calls_back: { with: cb_fn, context: cb_arg, times: many, runs_in: Controller },
                dispatches: none,
            },
            /// How many commands of the pair are out: submitted, and their callbacks not yet run.
            ///
            /// # Safety
            ///
            /// `qpair` is a live pair, used by this thread alone during the call.
            spdk_nvme_qpair_get_num_outstanding_reqs: {
                signature: unsafe extern "C" fn(qpair: *mut abi::spdk_nvme_qpair) -> u32,
                fails: never,
                from: "libspdk_nvme.so.17.0",
                on: qpair, moves_ownership: false,
                dispatches: none,
            },

            $($rest)*
        }
    };
}
