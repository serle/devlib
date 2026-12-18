//! The first part of the catalogue: the env layer's entries, and the NVMe driver's for a
//! controller and its namespaces. The macro here opens the one `catalogue!` block, and the rows
//! after these are handed to it.

/// Writes the family's catalogue: the rows below, then the rows it is given.
macro_rules! catalogue_with {
    ($($rest:tt)*) => {
        devlib::catalogue! {
            // SAFETY: every signature and type is SPDK 26.01's, from the installed headers; each
            // symbol is exported by the file its row names; each list of codes is the header's or
            // the source's.
            unsafe library: Spdk,
            file: "libspdk_env_dpdk.so.16.1",
            codes: crate::codes,
            dispatchers: {
                QueuePair: {
                    handle: abi::spdk_nvme_qpair, delivery: inline, thread: caller, at_destroy: runs,
                    inside: [spdk_nvme_ns_cmd_read, spdk_nvme_ns_cmd_write, spdk_nvme_ns_cmd_flush, spdk_nvme_ns_cmd_read_ext, spdk_nvme_ns_cmd_write_ext],
                },
                // The detach ends the queued aborts and the event requests through their
                // callbacks, and frees the pairs the controller still has.
                Controller: {
                    handle: abi::spdk_nvme_ctrlr, delivery: inline, thread: caller, at_destroy: runs,
                },
                Thread: {
                    handle: [abi::spdk_thread, abi::spdk_io_channel, abi::spdk_bdev_desc, abi::spdk_bdev, abi::spdk_bdev_io],
                    delivery: inline, thread: caller, at_destroy: later,
                    inside: [spdk_bdev_read_blocks, spdk_bdev_write_blocks, spdk_bdev_flush_blocks, spdk_bdev_free_io],
                },
            },
            functions: {
                // The env layer.

                /// Fills the options with their defaults. It keeps `opts_size` as it finds it and writes the
                /// whole structure, of the library's own size, whatever that field says.
                ///
                /// # Safety
                ///
                /// `opts` is valid for writes of `size_of::<abi::spdk_env_opts>()` bytes and its `opts_size`
                /// is set: `abi::spdk_env_opts::sized()`.
                spdk_env_opts_init: {
                    signature: unsafe extern "C" fn(opts: *mut abi::spdk_env_opts) -> (),
                    fails: never, on: none, moves_ownership: false,
                },
                /// Starts the env layer, and DPDK's EAL under it: once per process, before any other call.
                ///
                /// It changes which CPUs the calling thread may run on and starts threads of the library's own.
                /// A failure may leave the EAL started: it is started first, and what fails after it does not
                /// stop it. A bare -1 is the second half's failure, which has no reason. A second start with
                /// options answers `-EINVAL`, and where the EAL itself refuses a second start, `-EALREADY`.
                /// Any other code is the EAL's own, negated: whatever `rte_eal_init` reports.
                ///
                /// # Safety
                ///
                /// `opts` came from `spdk_env_opts_init`, and every string it points at is valid for the call.
                /// A null `opts` is allowed only after a start that succeeded: it starts the PCI layer again.
                /// No other thread calls the library during the call.
                spdk_env_init: {
                    signature: unsafe extern "C" fn(opts: *const abi::spdk_env_opts) -> c_int,
                    fails: { sentinel: -1, code: negated_errno },
                    environmental: [EACCES, EAGAIN, ENODEV, ENOMEM, ENOTSUP, EPROTO, EFAULT, ENOEXEC, EINVAL],
                    observed: [FAILED], misuse: [EALREADY],
                    on: none, moves_ownership: true,
                },
                /// Releases what the env layer holds. The EAL stays up: where SPDK started it, the library
                /// stops it as the process ends.
                ///
                /// # Safety
                ///
                /// The env layer was started, nothing of it is in use, and it is not used again.
                spdk_env_fini: {
                    signature: unsafe extern "C" fn() -> (),
                    fails: never, on: none, moves_ownership: true, undoes: true,
                },
                /// Starts the env layer over an EAL the program started itself with `rte_eal_init`.
                ///
                /// Over an EAL with no huge pages it answers a bare -1: only `spdk_env_init` can tell the env
                /// layer that there are none.
                ///
                /// # Safety
                ///
                /// The EAL is started, by this process, and `spdk_env_init` was not called.
                spdk_env_dpdk_post_init: {
                    signature: unsafe extern "C" fn(legacy_mem: bool) -> c_int,
                    fails: { sentinel: -1, code: negated_errno },
                    environmental: [EINVAL, ENOMEM], observed: [FAILED],
                    on: none, moves_ownership: true,
                },
                /// Releases what `spdk_env_dpdk_post_init` set up; the program then stops the EAL itself.
                ///
                /// # Safety
                ///
                /// The env layer was started by `spdk_env_dpdk_post_init`, and nothing of it is in use.
                spdk_env_dpdk_post_fini: {
                    signature: unsafe extern "C" fn() -> (),
                    fails: never, on: none, moves_ownership: true, undoes: true,
                },
                /// Whether the env layer reaches devices through an IOMMU (IOVA mode `VA` under VFIO):
                /// then a registration pins its pages; otherwise it records their physical addresses,
                /// and the pages must stay in place. `false` before a start.
                spdk_iommu_is_enabled: {
                    signature: unsafe extern "C" fn() -> bool,
                    fails: never, on: none, moves_ownership: false,
                },
                /// Whether the EAL was started by the program and not by `spdk_env_init`. `true` before any
                /// start, too.
                spdk_env_dpdk_external_init: {
                    signature: unsafe extern "C" fn() -> bool,
                    fails: never, on: none, moves_ownership: false,
                },
                /// Allocates zeroed memory from the env layer; with `SPDK_MALLOC_DMA` among the flags, memory a
                /// device may be given. It fails with no reason: for more than the env layer has, an alignment
                /// past 64 that is no power of two, no flag at all, and a call before the env layer started.
                ///
                /// # Safety
                ///
                /// `unused` is null. The memory is freed once, with `spdk_free`, when no command names it.
                /// Memory asked for without `SPDK_MALLOC_DMA` is given to no command.
                spdk_zmalloc: {
                    signature: unsafe extern "C" fn(size: usize, align: usize, unused: *mut u64, numa_id: c_int, flags: u32) -> *mut c_void,
                    fails: { sentinel: NULL, code: none }, environmental: [FAILED],
                    on: none, moves_ownership: true, refused_writes: nothing,
                },
                /// Frees memory from `spdk_zmalloc`; null is allowed.
                ///
                /// # Safety
                ///
                /// `buf` came from the env layer's allocation and is not used again. No command that names it
                /// is out: a timeout callback is not a command's end.
                spdk_free: {
                    signature: unsafe extern "C" fn(buf: *mut c_void) -> (),
                    fails: never, on: buf, moves_ownership: true, undoes: true,
                },
                /// Tells the env layer of memory the program got elsewhere, so that a command may use it. The
                /// range starts and ends on a 4 KiB boundary; one already registered answers `-EBUSY`.
                ///
                /// # Safety
                ///
                /// The range is mapped, and stays mapped and in place until it is unregistered.
                spdk_mem_register: {
                    signature: unsafe extern "C" fn(vaddr: *mut c_void, len: usize) -> c_int,
                    fails: { code: negated_errno }, environmental: [ENOMEM], misuse: [EINVAL, EBUSY],
                    on: vaddr, moves_ownership: true,
                },
                /// Takes a registered range back: the same range that was registered, whole. A range that was
                /// not registered as such answers `-EINVAL` and stays as it was.
                ///
                /// # Safety
                ///
                /// No command names memory of the range.
                spdk_mem_unregister: {
                    signature: unsafe extern "C" fn(vaddr: *mut c_void, len: usize) -> c_int,
                    fails: { code: negated_errno }, misuse: [EINVAL, ERANGE],
                    on: vaddr, moves_ownership: true, undoes: true,
                },
                /// The physical address of memory the env layer knows, or all bits set. Where the env layer
                /// runs without PCI it knows none, and answers all bits set for everything.
                ///
                /// # Safety
                ///
                /// `size` is null, or valid for a read and a write: it holds the length asked about, and is
                /// given the length that is contiguous from `buf`.
                spdk_vtophys: {
                    signature: unsafe extern "C" fn(buf: *const c_void, size: *mut u64) -> u64,
                    fails: { sentinel: u64::MAX, code: none }, environmental: [FAILED],
                    on: buf, moves_ownership: false, refused_writes: nothing,
                },
                /// Reads a PCI address written `domain:bus:device.function` or shorter. A failure leaves `addr`
                /// as it was.
                ///
                /// # Safety
                ///
                /// `addr` is valid for a write and `bdf` is a C string.
                spdk_pci_addr_parse: {
                    signature: unsafe extern "C" fn(addr: *mut abi::spdk_pci_addr, bdf: *const c_char) -> c_int,
                    fails: { code: negated_errno }, misuse: [EINVAL],
                    on: none, moves_ownership: false,
                },

                // The NVMe driver: where a controller is, attaching and detaching.

                /// Reads a transport id written as `key:value` words: `trtype`, `adrfam`, `traddr`, `trsvcid`,
                /// `subnqn`. It writes only the fields whose keys it meets, so `trid` starts as all zeros.
                ///
                /// An answer of 0 says the words were well formed: not that the transport exists in this build,
                /// nor that anything is at the address. An unknown key is skipped.
                ///
                /// # Safety
                ///
                /// `trid` is valid for a write and `str` is a C string.
                spdk_nvme_transport_id_parse: {
                    signature: unsafe extern "C" fn(trid: *mut abi::spdk_nvme_transport_id, str: *const c_char) -> c_int,
                    fails: { code: negated_errno }, misuse: [EINVAL],
                    from: "libspdk_nvme.so.17.0",
                    on: none, moves_ownership: false,
                },
                /// Fills a controller's options with their defaults, and stores `opts_size` in them.
                ///
                /// # Safety
                ///
                /// `opts` is valid for a write of `opts_size` bytes.
                spdk_nvme_ctrlr_get_default_ctrlr_opts: {
                    signature: unsafe extern "C" fn(opts: *mut abi::spdk_nvme_ctrlr_opts, opts_size: usize) -> (),
                    fails: never,
                    from: "libspdk_nvme.so.17.0",
                    on: none, moves_ownership: false,
                },
                /// Attaches the controller at `trid`, and waits until it is ready: a drive's own start-up
                /// time, or over fabrics the network's. It runs that exchange on the calling thread.
                ///
                /// Every failure is a null pointer with no reason, after very different waits: nothing
                /// listening answers in milliseconds, an address no machine has in about a second over RDMA and
                /// in two minutes over TCP. `errno` is not the reason.
                ///
                /// # Safety
                ///
                /// The env layer is started. `opts` is null, or options of `opts_size` bytes from
                /// `spdk_nvme_ctrlr_get_default_ctrlr_opts`. The controller is detached once.
                spdk_nvme_connect: {
                    signature: unsafe extern "C" fn(trid: *const abi::spdk_nvme_transport_id, opts: *const abi::spdk_nvme_ctrlr_opts, opts_size: usize) -> *mut abi::spdk_nvme_ctrlr,
                    fails: { sentinel: NULL, code: none }, environmental: [FAILED],
                    from: "libspdk_nvme.so.17.0",
                    on: none, moves_ownership: true, may_wait: true,
                },
                /// Finds the controllers at `trid`, asks `probe_cb` of each, and attaches those it accepts,
                /// telling `attach_cb` of each one attached. With the discovery NQN it reads a target's
                /// discovery log and treats each entry so.
                ///
                /// It answers -1 when nothing could be probed; a controller that failed to attach is not a
                /// failure of the call, so a caller counts its attach callbacks. A refused call runs no
                /// callback.
                ///
                /// # Safety
                ///
                /// The env layer is started. Each callback is sound for what the driver gives it, does not
                /// unwind, and `cb_ctx` is valid for them during the call. Every controller `attach_cb` is told
                /// of is the program's to detach.
                spdk_nvme_probe: {
                    signature: unsafe extern "C" fn(trid: *const abi::spdk_nvme_transport_id, cb_ctx: *mut c_void, probe_cb: Option<abi::spdk_nvme_probe_cb>, attach_cb: Option<abi::spdk_nvme_attach_cb>, remove_cb: Option<abi::spdk_nvme_remove_cb>) -> c_int,
                    fails: { sentinel: -1, code: none }, environmental: [FAILED],
                    from: "libspdk_nvme.so.17.0",
                    on: none, moves_ownership: true, refused_writes: nothing, may_wait: true,
                    calls_back: { with: remove_cb, context: cb_ctx, times: many, runs_in: Controller },
                    dispatches: [Controller, QueuePair],
                },
                /// Detaches a controller and waits for its shutdown.
                ///
                /// The header says -1 for a failure. The source of 26.01 has one, `-ENOMEM`, and it
                /// comes before anything is detached: the controller is then still attached and whole.
                ///
                /// # Safety
                ///
                /// `ctrlr` is attached, every queue pair of it is freed, and neither it nor a namespace of it
                /// is used again.
                spdk_nvme_detach: {
                    signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr) -> c_int,
                    fails: { code: negated_errno },
                    from: "libspdk_nvme.so.17.0",
                    on: ctrlr, moves_ownership: true, undoes: true, may_wait: true,
                    dispatches: [Controller, QueuePair],
                },
                /// Starts a detach that `spdk_nvme_detach_poll_async` finishes. A failure, `-ENOMEM`, comes
                /// before anything is detached: the caller still holds the controller.
                ///
                /// Where the controller is held more than once (a probe hands over one this process is
                /// attached to already, with one more reference), the call gives one reference back, answers
                /// 0 and leaves `*detach_ctx` as it was: with a null there, there is nothing to poll.
                ///
                /// # Safety
                ///
                /// As `spdk_nvme_detach`. `detach_ctx` points at a null pointer, or at a context an earlier
                /// call filled: anything else is a crash.
                spdk_nvme_detach_async: {
                    signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr, detach_ctx: *mut *mut abi::spdk_nvme_detach_ctx) -> c_int,
                    fails: { code: negated_errno },
                    from: "libspdk_nvme.so.17.0",
                    on: ctrlr, moves_ownership: true, undoes: true,
                    dispatches: [Controller, QueuePair],
                },
                /// Moves the detaches of a context on: `-EAGAIN` until all are done, then 0, and the context is
                /// then freed. `-EAGAIN` is "call again", which the world is told as an answer and not as a
                /// failure. A null context is answered `-EINVAL`.
                ///
                /// # Safety
                ///
                /// `detach_ctx` came from `spdk_nvme_detach_async` and has not yet answered 0.
                spdk_nvme_detach_poll_async: {
                    signature: unsafe extern "C" fn(detach_ctx: *mut abi::spdk_nvme_detach_ctx) -> c_int,
                    fails: { code: negated_errno, except: [EAGAIN] }, misuse: [EINVAL],
                    from: "libspdk_nvme.so.17.0",
                    on: detach_ctx, moves_ownership: true, undoes: true, poll: { empty: EAGAIN },
                    dispatches: [Controller, QueuePair],
                },

                // What a controller and its namespaces say of themselves.

                /// What the controller said of itself when it was attached: the driver's copy, good until the
                /// controller is detached.
                ///
                /// # Safety
                ///
                /// `ctrlr` is attached.
                spdk_nvme_ctrlr_get_data: {
                    signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr) -> *const abi::spdk_nvme_ctrlr_data,
                    fails: never,
                    from: "libspdk_nvme.so.17.0",
                    on: ctrlr, moves_ownership: false,
                    dispatches: none,
                },
                /// The number of the first active namespace, or 0 for none.
                ///
                /// # Safety
                ///
                /// `ctrlr` is attached.
                spdk_nvme_ctrlr_get_first_active_ns: {
                    signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr) -> u32,
                    fails: never,
                    from: "libspdk_nvme.so.17.0",
                    on: ctrlr, moves_ownership: false,
                    dispatches: none,
                },
                /// The number of the active namespace after `prev_nsid`, or 0 for no more.
                ///
                /// # Safety
                ///
                /// `ctrlr` is attached.
                spdk_nvme_ctrlr_get_next_active_ns: {
                    signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr, prev_nsid: u32) -> u32,
                    fails: never,
                    from: "libspdk_nvme.so.17.0",
                    on: ctrlr, moves_ownership: false,
                    dispatches: none,
                },
                /// The namespace numbered `ns_id`, or null, with no reason: for 0 and for a number past the
                /// last, which is the caller's mistake, and when the driver, which makes a namespace's record
                /// the first time it is asked for, has no memory for it.
                ///
                /// # Safety
                ///
                /// `ctrlr` is attached. The namespace is good until the controller is reset or detached.
                spdk_nvme_ctrlr_get_ns: {
                    signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr, ns_id: u32) -> *mut abi::spdk_nvme_ns,
                    fails: { sentinel: NULL, code: none }, environmental: [FAILED],
                    from: "libspdk_nvme.so.17.0",
                    on: ctrlr, moves_ownership: false,
                    dispatches: none,
                },
                /// Reserves the whole controller memory buffer for data: its size in bytes, or a negated
                /// errno (`-ENOTSUP` for a controller with no buffer, or whose queues are placed in it).
                ///
                /// # Safety
                ///
                /// `ctrlr` is attached.
                spdk_nvme_ctrlr_reserve_cmb: {
                    signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr) -> c_int,
                    fails: { code: negated_errno }, environmental: [ENOTSUP], misuse: [EINVAL],
                    from: "libspdk_nvme.so.17.0",
                    on: ctrlr, moves_ownership: false,
                    dispatches: none,
                },
                /// Maps the reserved buffer into the process, its length stored through `size`: the
                /// address, or null with no reason (no buffer reserved, or a transport that cannot map
                /// it). The mapping is write-combined on a drive: the host stores to it, and reads are slow
                /// and uncached.
                ///
                /// # Safety
                ///
                /// `ctrlr` is attached and its buffer reserved, and `size` is valid for a write.
                spdk_nvme_ctrlr_map_cmb: {
                    signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr, size: *mut usize) -> *mut c_void,
                    fails: { sentinel: NULL, code: none }, environmental: [FAILED],
                    from: "libspdk_nvme.so.17.0",
                    on: ctrlr, moves_ownership: true, refused_writes: nothing,
                    dispatches: none,
                },
                /// Unmaps the controller memory buffer.
                ///
                /// # Safety
                ///
                /// `ctrlr` is attached and its buffer mapped; no command names the buffer, and the
                /// mapping is not used again.
                spdk_nvme_ctrlr_unmap_cmb: {
                    signature: unsafe extern "C" fn(ctrlr: *mut abi::spdk_nvme_ctrlr) -> (),
                    fails: never,
                    from: "libspdk_nvme.so.17.0",
                    on: ctrlr, moves_ownership: true, undoes: true,
                    dispatches: none,
                },
                /// The namespace's number.
                ///
                /// # Safety
                ///
                /// `ns` is a namespace of an attached controller that was not reset since.
                spdk_nvme_ns_get_id: {
                    signature: unsafe extern "C" fn(ns: *mut abi::spdk_nvme_ns) -> u32,
                    fails: never,
                    from: "libspdk_nvme.so.17.0",
                    on: ns, moves_ownership: false,
                },
                /// The size of a block, in bytes.
                ///
                /// # Safety
                ///
                /// `ns` is a namespace of an attached controller that was not reset since.
                spdk_nvme_ns_get_sector_size: {
                    signature: unsafe extern "C" fn(ns: *mut abi::spdk_nvme_ns) -> u32,
                    fails: never,
                    from: "libspdk_nvme.so.17.0",
                    on: ns, moves_ownership: false,
                },
                /// How many blocks the namespace has.
                ///
                /// # Safety
                ///
                /// `ns` is a namespace of an attached controller that was not reset since.
                spdk_nvme_ns_get_num_sectors: {
                    signature: unsafe extern "C" fn(ns: *mut abi::spdk_nvme_ns) -> u64,
                    fails: never,
                    from: "libspdk_nvme.so.17.0",
                    on: ns, moves_ownership: false,
                },
                /// The largest transfer one command of the drive carries, in bytes. A longer read or write is
                /// split by the driver.
                ///
                /// # Safety
                ///
                /// `ns` is a namespace of an attached controller that was not reset since.
                spdk_nvme_ns_get_max_io_xfer_size: {
                    signature: unsafe extern "C" fn(ns: *mut abi::spdk_nvme_ns) -> u32,
                    fails: never,
                    from: "libspdk_nvme.so.17.0",
                    on: ns, moves_ownership: false,
                },
                /// What the namespace supports, as the bits of `abi::spdk_nvme_ns_flags`.
                ///
                /// # Safety
                ///
                /// `ns` is a namespace of an attached controller that was not reset since.
                spdk_nvme_ns_get_flags: {
                    signature: unsafe extern "C" fn(ns: *mut abi::spdk_nvme_ns) -> u32,
                    fails: never,
                    from: "libspdk_nvme.so.17.0",
                    on: ns, moves_ownership: false,
                },
                /// What the namespace said of itself: the driver's copy, good as long as the namespace is.
                ///
                /// # Safety
                ///
                /// `ns` is a namespace of an attached controller that was not reset since.
                spdk_nvme_ns_get_data: {
                    signature: unsafe extern "C" fn(ns: *mut abi::spdk_nvme_ns) -> *const abi::spdk_nvme_ns_data,
                    fails: never,
                    from: "libspdk_nvme.so.17.0",
                    on: ns, moves_ownership: false,
                },

                $($rest)*
            },
        }
    };
}
