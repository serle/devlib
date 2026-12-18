//! DPDK's entries, as world calls: the exported functions, the library's data the bursts read,
//! its two thread-local words, and the three header functions written again in Rust.
//!
//! Every signature is the one in the headers of DPDK 25.11. A failure is reported in one of
//! two places: a port's, a queue's and a flow rule's calls answer a negated errno; the
//! environment's, a pool's, memory's and a dynamic field's answer -1 or null and leave the
//! reason in `rte_errno`, a word per thread.

use core::ffi::{c_char, c_int, c_uint, c_void};

use devlib::ThreadLocal;

use crate::library::Dpdk;
use crate::{abi, inline};

devlib::catalogue! {
    // SAFETY: every signature and type is DPDK 25.11's, from the installed headers; each
    // symbol is exported by the file its row names; each list of codes is the header's.
    unsafe library: Dpdk,
    file: "librte_eal.so.26",
    codes: crate::codes,
    dispatchers: {
        // A queue's callbacks run inside each burst on it, on the burst's thread; a port is
        // named by its number. Closing the port runs none.
        Port: { handle: u16, delivery: inline, thread: caller, at_destroy: never },
        // A function launched on a worker runs there, once, whatever the launcher does.
        Lcore: { handle: c_uint, delivery: concurrent, thread: library, at_destroy: later },
    },
    code_lists: {
        FLOW: [ENOSYS, ENOTSUP, ENOMEM, EIO, EBUSY, EEXIST],
    },
    thread_locals: {
        /// The calling thread's `rte_errno`: why the last failed call of the environment, a
        /// pool, memory or a dynamic field failed. It means something only after a failure.
        per_lcore__rte_errno: { type: c_int },
        /// The calling thread's lcore number; `u32::MAX` on a thread DPDK does not know.
        per_lcore__lcore_id: { type: c_uint },
    },
    globals: {
        /// One row per port: the driver's burst functions and its queues. `rte_eth_dev_start`
        /// fills a port's row, and `rte_eth_dev_stop` puts back functions that answer 0.
        rte_eth_fp_ops: { type: abi::rte_eth_fp_ops, from: "librte_ethdev.so.26" },
        /// Every registered pool driver.
        rte_mempool_ops_table: { type: abi::rte_mempool_ops_table, from: "librte_mempool.so.26" },
    },
    functions: {
        // The environment.

        /// Starts the EAL: once per process, before any other call.
        ///
        /// It changes which CPUs the calling thread may run on, and starts threads of the
        /// library's own. A second start answers -1 with `EALREADY`.
        ///
        /// # Safety
        ///
        /// `argv` is a list of `argc` C strings, ended by a null pointer, that lives for the
        /// process; the library may reorder it. Standard input is not a descriptor the
        /// program needs: the library writes to it if work is launched on a core that is not
        /// enabled.
        rte_eal_init: {
            signature: unsafe extern "C" fn(argc: c_int, argv: *mut *mut c_char) -> c_int,
            fails: { sentinel: -1, code: { library: per_lcore__rte_errno } },
            environmental: [EACCES, EAGAIN, ENODEV, ENOMEM, ENOTSUP, EPROTO, EFAULT, ENOEXEC],
            misuse: [EINVAL, EALREADY],
            on: none, moves_ownership: true, refused_writes: nothing,
        },
        /// Stops the EAL. It cannot be started again, and two of its threads stay.
        ///
        /// The header says it answers `-EFAULT` when not everything was released. DPDK
        /// 25.11.3's `eal.c` has one failure, a second call, which answers -1 with `EALREADY`
        /// in `rte_errno`; every release step after that check runs and its answer is not
        /// read. So no failure leaves the EAL up, and no test may ask for one.
        rte_eal_cleanup: {
            signature: unsafe extern "C" fn() -> c_int,
            fails: { sentinel: -1, code: { library: per_lcore__rte_errno } }, misuse: [EALREADY],
            on: none, moves_ownership: true, undoes: true,
        },
        /// What kind of process this is; `PRIMARY` before a start, too.
        rte_eal_process_type: {
            signature: unsafe extern "C" fn() -> abi::rte_proc_type_t,
            fails: never, on: none, moves_ownership: false,
        },
        /// How addresses are given to devices; 0 means the EAL is not started.
        rte_eal_iova_mode: {
            signature: unsafe extern "C" fn() -> abi::rte_iova_mode,
            fails: never, on: none, moves_ownership: false,
        },
        /// How many lcores are enabled; 0 means the EAL is not started.
        rte_lcore_count: {
            signature: unsafe extern "C" fn() -> c_uint,
            fails: never, on: none, moves_ownership: false,
        },
        /// Runs `f(arg)` on a worker lcore. A refusal leaves both the caller's.
        ///
        /// # Safety
        ///
        /// The EAL is started and `worker_id` is an enabled worker: for a core that is not
        /// enabled the library writes to descriptor 0 and waits for an answer there. `arg` is
        /// valid for what `f` does with it on that thread, until `rte_eal_wait_lcore` returns.
        rte_eal_remote_launch: {
            signature: unsafe extern "C" fn(f: abi::lcore_function_t, arg: *mut c_void, worker_id: c_uint) -> c_int,
            fails: { code: negated_errno }, environmental: [EBUSY, EPIPE],
            on: worker_id, dispatches: none, moves_ownership: true, refused_writes: nothing,
            calls_back: { with: f, context: arg, times: once, runs_in: library_thread },
            lends: { memory: [], until: calls_back, refused: handed_back },
        },
        /// Waits for a worker's function and answers whatever it returned: no number in the
        /// answer is a failure.
        rte_eal_wait_lcore: {
            signature: unsafe extern "C" fn(worker_id: c_uint) -> c_int,
            fails: never, on: worker_id, dispatches: none, moves_ownership: false, may_wait: true,
        },
        /// Gives the calling thread, one of the program's own, an lcore number, and with it a
        /// cache in every pool.
        rte_thread_register: {
            signature: unsafe extern "C" fn() -> c_int,
            fails: { sentinel: -1, code: { library: per_lcore__rte_errno } },
            environmental: [ENOMEM, ENOTSUP], misuse: [EINVAL],
            on: none, moves_ownership: true,
        },
        /// Gives the calling thread's lcore number back.
        rte_thread_unregister: {
            signature: unsafe extern "C" fn() -> (),
            fails: never, on: none, moves_ownership: true, undoes: true,
        },
        /// Waits for events on an epoll instance, as `epoll_wait` does, and runs each event's
        /// function. It waits again after a signal, so no failure of its surroundings ends it.
        rte_epoll_wait: {
            signature: unsafe extern "C" fn(epfd: c_int, events: *mut abi::rte_epoll_event, maxevents: c_int, timeout: c_int) -> c_int,
            fails: { sentinel: -1, code: errno },
            on: none, moves_ownership: false, may_wait: true,
        },

        // External memory.

        /// Tells DPDK of memory it did not allocate, so that a pool or a device may use it.
        rte_extmem_register: {
            signature: unsafe extern "C" fn(va_addr: *mut c_void, len: usize, iova_addrs: *mut abi::rte_iova_t, n_pages: c_uint, page_sz: usize) -> c_int,
            fails: { sentinel: -1, code: { library: per_lcore__rte_errno } },
            environmental: [ENOSPC, ENOMEM], misuse: [EINVAL, EEXIST],
            on: va_addr, moves_ownership: true, refused_writes: nothing,
        },
        /// Takes registered memory back. Nothing of DPDK's may still use it.
        rte_extmem_unregister: {
            signature: unsafe extern "C" fn(va_addr: *mut c_void, len: usize) -> c_int,
            fails: { sentinel: -1, code: { library: per_lcore__rte_errno } },
            misuse: [EINVAL, ENOENT],
            on: va_addr, moves_ownership: true, undoes: true,
        },
        /// Attaches, in a secondary process, to memory the primary registered.
        rte_extmem_attach: {
            signature: unsafe extern "C" fn(va_addr: *mut c_void, len: usize) -> c_int,
            fails: { sentinel: -1, code: { library: per_lcore__rte_errno } },
            misuse: [EINVAL, ENOENT],
            on: va_addr, moves_ownership: true,
        },
        /// Detaches from memory attached with `rte_extmem_attach`.
        rte_extmem_detach: {
            signature: unsafe extern "C" fn(va_addr: *mut c_void, len: usize) -> c_int,
            fails: { sentinel: -1, code: { library: per_lcore__rte_errno } },
            misuse: [EINVAL, ENOENT],
            on: va_addr, moves_ownership: true, undoes: true,
        },
        /// Maps registered memory for a device. A failure is any negative answer: the bus
        /// driver's own answer is passed on unread.
        ///
        /// # Safety
        ///
        /// `dev` is a device `rte_eth_dev_info_get` answered, never null: a null device is a
        /// crash, not a code. The range is registered.
        rte_dev_dma_map: {
            signature: unsafe extern "C" fn(dev: *mut abi::rte_device, addr: *mut c_void, iova: u64, len: usize) -> c_int,
            fails: { below: 0, code: { library: per_lcore__rte_errno } },
            environmental: [ENOTSUP, ENOMEM], misuse: [EINVAL],
            on: dev, moves_ownership: true, refused_writes: nothing,
        },
        /// Undoes a device mapping.
        ///
        /// DPDK 25.11.3's `eal_common_dev.c` answers -1 with `ENOTSUP` where the bus has no
        /// unmapping or the length is 0, and with `EINVAL` for memory that is not registered,
        /// before anything is undone; otherwise the answer is the bus driver's own, and what a
        /// driver that fails has already undone is not said. So no test may ask for a failure.
        ///
        /// # Safety
        ///
        /// As `rte_dev_dma_map`; the device no longer reads or writes the range.
        rte_dev_dma_unmap: {
            signature: unsafe extern "C" fn(dev: *mut abi::rte_device, addr: *mut c_void, iova: u64, len: usize) -> c_int,
            fails: { below: 0, code: { library: per_lcore__rte_errno } }, misuse: [EINVAL, ENOTSUP],
            on: dev, moves_ownership: true, undoes: true,
        },
        /// The physical address behind a virtual one; `u64::MAX` where the process may not
        /// know, as an ordinary user may not.
        rte_mem_virt2phy: {
            signature: unsafe extern "C" fn(virt: *const c_void) -> abi::phys_addr_t,
            fails: { sentinel: u64::MAX, code: none }, environmental: [FAILED],
            on: virt, moves_ownership: false,
        },
        /// The address a device is given for a virtual one; `u64::MAX` for none.
        rte_mem_virt2iova: {
            signature: unsafe extern "C" fn(virt: *const c_void) -> abi::rte_iova_t,
            fails: { sentinel: u64::MAX, code: none }, environmental: [FAILED],
            on: virt, moves_ownership: false,
        },

        // Pools and packets.

        /// Creates a pool of packets.
        rte_pktmbuf_pool_create: {
            signature: unsafe extern "C" fn(name: *const c_char, n: c_uint, cache_size: c_uint, priv_size: u16, data_room_size: u16, socket_id: c_int) -> *mut abi::rte_mempool,
            fails: { sentinel: NULL, code: { library: per_lcore__rte_errno } },
            environmental: [ENOMEM, ENOSPC], misuse: [EINVAL, EEXIST],
            from: "librte_mbuf.so.26", on: none, moves_ownership: true,
        },
        /// Creates a pool of packets whose data is in memory DPDK did not allocate.
        rte_pktmbuf_pool_create_extbuf: {
            signature: unsafe extern "C" fn(name: *const c_char, n: c_uint, cache_size: c_uint, priv_size: u16, data_room_size: u16, socket_id: c_int, ext_mem: *const abi::rte_pktmbuf_extmem, ext_num: c_uint) -> *mut abi::rte_mempool,
            fails: { sentinel: NULL, code: { library: per_lcore__rte_errno } },
            environmental: [ENOMEM, ENOSPC], misuse: [EINVAL, EEXIST],
            from: "librte_mbuf.so.26", on: none, moves_ownership: true,
        },
        /// Frees a pool and unmaps its memory, whoever still holds a packet of it.
        rte_mempool_free: {
            signature: unsafe extern "C" fn(mp: *mut abi::rte_mempool) -> (),
            fails: never, from: "librte_mempool.so.26", on: mp, moves_ownership: true, undoes: true,
        },
        /// How many packets of the pool are free. It walks every lcore's cache, and may be
        /// stale while others allocate.
        rte_mempool_avail_count: {
            signature: unsafe extern "C" fn(mp: *const abi::rte_mempool) -> c_uint,
            fails: never, from: "librte_mempool.so.26", on: mp, moves_ownership: false,
        },
        /// Runs `mem_cb` for each memory chunk of the pool, in order, inside the call, and
        /// answers how many chunks there were.
        ///
        /// # Safety
        ///
        /// The pool is live; `mem_cb` does with `mem_cb_arg` only what the caller made it for,
        /// and does not unwind.
        rte_mempool_mem_iter: {
            signature: unsafe extern "C" fn(mp: *mut abi::rte_mempool, mem_cb: abi::rte_mempool_mem_cb_t, mem_cb_arg: *mut c_void) -> u32,
            fails: never, from: "librte_mempool.so.26", on: mp, moves_ownership: false,
            calls_back: { with: mem_cb, context: mem_cb_arg, times: many, runs_in: call },
        },
        /// How many packets of the pool are out.
        rte_mempool_in_use_count: {
            signature: unsafe extern "C" fn(mp: *const abi::rte_mempool) -> c_uint,
            fails: never, from: "librte_mempool.so.26", on: mp, moves_ownership: false,
        },
        /// Gives `count` packets back to their pools. An attached buffer's free callback runs
        /// inside it, on this thread, when its last reference goes.
        rte_pktmbuf_free_bulk: {
            signature: unsafe extern "C" fn(mbufs: *mut *mut abi::rte_mbuf, count: c_uint) -> (),
            fails: never, from: "librte_mbuf.so.26", on: none, moves_ownership: true, undoes: true,
        },
        /// Claims bytes of every packet's header for a field; it answers the field's offset.
        rte_mbuf_dynfield_register: {
            signature: unsafe extern "C" fn(params: *const abi::rte_mbuf_dynfield) -> c_int,
            fails: { sentinel: -1, code: { library: per_lcore__rte_errno } },
            environmental: [ENOENT, ENOMEM], misuse: [EINVAL, EEXIST, EPERM, ENAMETOOLONG],
            from: "librte_mbuf.so.26", on: none, moves_ownership: false,
        },
        /// The same, at an offset the caller names: `EBUSY` where those bytes are taken.
        rte_mbuf_dynfield_register_offset: {
            signature: unsafe extern "C" fn(params: *const abi::rte_mbuf_dynfield, offset: usize) -> c_int,
            fails: { sentinel: -1, code: { library: per_lcore__rte_errno } },
            environmental: [ENOENT, ENOMEM], misuse: [EINVAL, EEXIST, EPERM, ENAMETOOLONG, EBUSY],
            from: "librte_mbuf.so.26", on: none, moves_ownership: false,
        },
        /// Finds a registered field by name; it answers the field's offset.
        rte_mbuf_dynfield_lookup: {
            signature: unsafe extern "C" fn(name: *const c_char, params: *mut abi::rte_mbuf_dynfield) -> c_int,
            fails: { sentinel: -1, code: { library: per_lcore__rte_errno } },
            environmental: [ENOENT],
            from: "librte_mbuf.so.26", on: none, moves_ownership: false, refused_writes: nothing,
        },
        /// Claims a bit of every packet's flags; it answers the bit's number.
        rte_mbuf_dynflag_register: {
            signature: unsafe extern "C" fn(params: *const abi::rte_mbuf_dynflag) -> c_int,
            fails: { sentinel: -1, code: { library: per_lcore__rte_errno } },
            environmental: [ENOENT, ENOMEM], misuse: [EINVAL, EEXIST, EPERM, ENAMETOOLONG],
            from: "librte_mbuf.so.26", on: none, moves_ownership: false,
        },
        /// Finds a registered flag by name; it answers the bit's number.
        rte_mbuf_dynflag_lookup: {
            signature: unsafe extern "C" fn(name: *const c_char, params: *mut abi::rte_mbuf_dynflag) -> c_int,
            fails: { sentinel: -1, code: { library: per_lcore__rte_errno } },
            environmental: [ENOENT],
            from: "librte_mbuf.so.26", on: none, moves_ownership: false, refused_writes: nothing,
        },
        /// Registers the receive timestamp's field and flag, or finds them: a second call
        /// gives the same answers. A caller reads neither argument after a failure.
        rte_mbuf_dyn_rx_timestamp_register: {
            signature: unsafe extern "C" fn(field_offset: *mut c_int, rx_flag: *mut u64) -> c_int,
            fails: { sentinel: -1, code: { library: per_lcore__rte_errno } },
            environmental: [ENOENT, ENOMEM], misuse: [EEXIST, EPERM],
            from: "librte_mbuf.so.26", on: none, moves_ownership: false, refused_writes: nothing,
        },

        // Ports.

        /// How many ports there are.
        rte_eth_dev_count_avail: {
            signature: unsafe extern "C" fn() -> u16,
            fails: never, from: "librte_ethdev.so.26", on: none, moves_ownership: false,
        },
        /// A port's number, by its device's name.
        rte_eth_dev_get_port_by_name: {
            signature: unsafe extern "C" fn(name: *const c_char, port_id: *mut u16) -> c_int,
            fails: { code: negated_errno }, environmental: [ENODEV], misuse: [EINVAL],
            from: "librte_ethdev.so.26", on: none, moves_ownership: false, refused_writes: nothing,
        },
        /// What a port says of itself. Never read `dev_info` after a failure.
        ///
        /// A refused call leaves `dev_info` all zeros, which is what DPDK 25.11.3 leaves when
        /// the driver's own answer is a failure. It is not what the listed `-ENOTSUP` leaves on
        /// the real library: a driver with no such function is answered after the library has
        /// filled in its defaults (the descriptor limits, the device, the MTU bounds), so
        /// those fields are set there and zero here.
        rte_eth_dev_info_get: {
            signature: unsafe extern "C" fn(port_id: u16, dev_info: *mut abi::rte_eth_dev_info) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false, refused_writes: { dev_info: zero },
        },
        /// Configures a stopped port: how many queues, and how they are used.
        rte_eth_dev_configure: {
            signature: unsafe extern "C" fn(port_id: u16, nb_rx_queue: u16, nb_tx_queue: u16, eth_conf: *const abi::rte_eth_conf) -> c_int,
            fails: { code: negated_errno }, environmental: [EIO, ENOMEM, ENOTSUP], misuse: [ENODEV, EINVAL, EBUSY],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true,
        },
        /// Sets a receive queue up over a pool, which must outlive the port.
        rte_eth_rx_queue_setup: {
            signature: unsafe extern "C" fn(port_id: u16, rx_queue_id: u16, nb_rx_desc: u16, socket_id: c_uint, rx_conf: *const abi::rte_eth_rxconf, mb_pool: *mut abi::rte_mempool) -> c_int,
            fails: { code: negated_errno }, environmental: [EIO, ENOMEM, ENOTSUP], misuse: [ENODEV, EINVAL, EBUSY],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true, refused_writes: nothing,
        },
        /// Sets a transmit queue up.
        rte_eth_tx_queue_setup: {
            signature: unsafe extern "C" fn(port_id: u16, tx_queue_id: u16, nb_tx_desc: u16, socket_id: c_uint, tx_conf: *const abi::rte_eth_txconf) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOMEM, ENOTSUP], misuse: [ENODEV, EINVAL, EBUSY],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true,
        },
        /// Starts a port: its row of `rte_eth_fp_ops` is filled. It does not check that the
        /// queues were set up, and a burst on one that was not is a crash.
        rte_eth_dev_start: {
            signature: unsafe extern "C" fn(port_id: u16) -> c_int,
            fails: { code: negated_errno }, environmental: [EIO, EAGAIN, ENOTSUP], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true,
        },
        /// Stops a port. No burst on it may run meanwhile. Stopping twice answers 0.
        ///
        /// A driver's stop can fail (the header names `-EBUSY` and `-EIO`). DPDK 25.11.3's
        /// `rte_ethdev.c` has by then put back the port's burst functions that answer 0, and
        /// leaves the port marked started: neither the state before the call nor a stopped
        /// port. A refusal, which makes no call, could not stand for that, so no test may ask
        /// for one. `-ENOTSUP` is a driver with no stop, before anything is changed.
        rte_eth_dev_stop: {
            signature: unsafe extern "C" fn(port_id: u16) -> c_int,
            fails: { code: negated_errno }, misuse: [ENODEV, EINVAL, ENOTSUP],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true, undoes: true,
        },
        /// Closes a stopped port, which frees the packets its queues hold. The number is then
        /// no port's.
        ///
        /// A driver's close can fail (`-EIO`, `-EBUSY`), and the port is gone all the same:
        /// DPDK 25.11.3's `rte_ethdev.c` calls `rte_eth_dev_release_port` whatever the driver
        /// answered, and returns the first failure. A refusal would answer the code with the
        /// port, its queues and its callbacks still there, so no test may ask for one. A
        /// started port (`-EINVAL`, in the primary process) and a driver with no close
        /// (`-ENOTSUP`) are answered before anything is released.
        rte_eth_dev_close: {
            signature: unsafe extern "C" fn(port_id: u16) -> c_int,
            fails: { code: negated_errno }, misuse: [ENODEV, EINVAL, ENOTSUP],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true, undoes: true,
        },
        /// Stops one receive queue of a started port: the driver stops its ring and frees the
        /// packets in it to their pool. A queue already stopped answers 0. `-EIO` is a removed
        /// device: the driver's stop has run all the same, in software alone (`eth_err`, DPDK
        /// 25.11.3). A refusal, which makes no call, could not stand for that, so no test may
        /// ask for one. `-ENOTSUP` (a driver with no per-queue stop) and `-EINVAL` (a hairpin or
        /// unknown queue) are answered before anything is changed.
        rte_eth_dev_rx_queue_stop: {
            signature: unsafe extern "C" fn(port_id: u16, rx_queue_id: u16) -> c_int,
            fails: { code: negated_errno }, misuse: [ENODEV, EINVAL, ENOTSUP, EIO],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true, undoes: true,
        },
        /// Starts a receive queue a stop left stopped: the driver fills its ring from its pool.
        rte_eth_dev_rx_queue_start: {
            signature: unsafe extern "C" fn(port_id: u16, rx_queue_id: u16) -> c_int,
            fails: { code: negated_errno }, environmental: [EIO, ENOMEM, ENOTSUP], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true,
        },
        /// The NUMA node a port is on; -1 says "cannot tell", and is no failure.
        rte_eth_dev_socket_id: {
            signature: unsafe extern "C" fn(port_id: u16) -> c_int,
            fails: never, from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false,
        },
        /// A port's Ethernet address.
        rte_eth_macaddr_get: {
            signature: unsafe extern "C" fn(port_id: u16, mac_addr: *mut abi::rte_ether_addr) -> c_int,
            fails: { code: negated_errno }, misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false,
        },
        /// Sets a port's Ethernet address.
        rte_eth_dev_default_mac_addr_set: {
            signature: unsafe extern "C" fn(port_id: u16, mac_addr: *mut abi::rte_ether_addr) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EEXIST], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false, refused_writes: nothing,
        },
        /// Sets the multicast addresses a port receives.
        rte_eth_dev_set_mc_addr_list: {
            signature: unsafe extern "C" fn(port_id: u16, mc_addr_set: *mut abi::rte_ether_addr, nb_mc_addr: u32) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, ENOSPC, EIO], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false, refused_writes: nothing,
        },
        /// Sets a port's MTU.
        rte_eth_dev_set_mtu: {
            signature: unsafe extern "C" fn(port_id: u16, mtu: u16) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV, EINVAL, EBUSY],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false,
        },
        /// Receives every packet, whatever its address.
        rte_eth_promiscuous_enable: {
            signature: unsafe extern "C" fn(port_id: u16) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO, EAGAIN], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false,
        },
        /// Receives only packets for the port's addresses.
        rte_eth_promiscuous_disable: {
            signature: unsafe extern "C" fn(port_id: u16) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO, EAGAIN], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false,
        },
        /// Receives every multicast packet.
        rte_eth_allmulticast_enable: {
            signature: unsafe extern "C" fn(port_id: u16) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO, EAGAIN], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false,
        },
        /// Receives only the multicast packets asked for.
        rte_eth_allmulticast_disable: {
            signature: unsafe extern "C" fn(port_id: u16) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO, EAGAIN], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false,
        },
        /// A port's link, as last seen: it does not wait for the link to settle.
        rte_eth_link_get_nowait: {
            signature: unsafe extern "C" fn(port_id: u16, link: *mut abi::rte_eth_link) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false, refused_writes: nothing,
        },
        /// A port's counters. After a failure `stats` holds zeros.
        rte_eth_stats_get: {
            signature: unsafe extern "C" fn(port_id: u16, stats: *mut abi::rte_eth_stats) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false, refused_writes: { stats: zero },
        },
        /// Sets the key and the hashed headers of receive-side scaling.
        rte_eth_dev_rss_hash_update: {
            signature: unsafe extern "C" fn(port_id: u16, rss_conf: *mut abi::rte_eth_rss_conf) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false, refused_writes: nothing,
        },
        /// Reads them. A caller reads `rss_conf` only after success.
        rte_eth_dev_rss_hash_conf_get: {
            signature: unsafe extern "C" fn(port_id: u16, rss_conf: *mut abi::rte_eth_rss_conf) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false, refused_writes: nothing,
        },
        /// Sets entries of the receive-side scaling table.
        rte_eth_dev_rss_reta_update: {
            signature: unsafe extern "C" fn(port_id: u16, reta_conf: *mut abi::rte_eth_rss_reta_entry64, reta_size: u16) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false, refused_writes: nothing,
        },
        /// Reads entries of the receive-side scaling table.
        rte_eth_dev_rss_reta_query: {
            signature: unsafe extern "C" fn(port_id: u16, reta_conf: *mut abi::rte_eth_rss_reta_entry64, reta_size: u16) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false, refused_writes: nothing,
        },
        // The bursts' exported halves, and callbacks.

        /// Runs a queue's receive callbacks over a burst's packets: the exported half of
        /// `rx_burst`. A callback may free or keep packets; the answer is how many are left.
        rte_eth_call_rx_callbacks: {
            signature: unsafe extern "C" fn(port_id: u16, queue_id: u16, rx_pkts: *mut *mut abi::rte_mbuf, nb_rx: u16, nb_pkts: u16, opaque: *mut c_void) -> u16,
            fails: never, from: "librte_ethdev.so.26", on: port_id, dispatches: Port, moves_ownership: true,
        },
        /// Runs a queue's transmit callbacks over the packets to send: the exported half of
        /// `tx_burst`. The answer is how many to send.
        rte_eth_call_tx_callbacks: {
            signature: unsafe extern "C" fn(port_id: u16, queue_id: u16, tx_pkts: *mut *mut abi::rte_mbuf, nb_pkts: u16, opaque: *mut c_void) -> u16,
            fails: never, from: "librte_ethdev.so.26", on: port_id, dispatches: Port, moves_ownership: true,
        },
        /// Adds a receive callback to a queue. It runs inside each burst, on the burst's
        /// thread, on an empty burst too.
        ///
        /// # Safety
        ///
        /// `fn_` and `user_param` stay valid until a burst begun after the callback's removal
        /// has finished on the queue's thread: removing it frees nothing.
        rte_eth_add_rx_callback: {
            signature: unsafe extern "C" fn(port_id: u16, queue_id: u16, fn_: abi::rte_rx_callback_fn, user_param: *mut c_void) -> *const abi::rte_eth_rxtx_callback,
            fails: { sentinel: NULL, code: { library: per_lcore__rte_errno } },
            environmental: [ENOMEM, ENOTSUP], misuse: [EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true, refused_writes: nothing,
            calls_back: { with: fn_, context: user_param, times: many, runs_in: Port },
        },
        /// Adds a transmit callback to a queue. It runs before the driver, inside each burst.
        ///
        /// # Safety
        ///
        /// As `rte_eth_add_rx_callback`. A callback that frees a packet needs every sender on
        /// the queue to know: the sender is told only how many the driver took, and cannot
        /// tell a freed packet from one that found the queue full.
        rte_eth_add_tx_callback: {
            signature: unsafe extern "C" fn(port_id: u16, queue_id: u16, fn_: abi::rte_tx_callback_fn, user_param: *mut c_void) -> *const abi::rte_eth_rxtx_callback,
            fails: { sentinel: NULL, code: { library: per_lcore__rte_errno } },
            environmental: [ENOMEM, ENOTSUP], misuse: [EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true, refused_writes: nothing,
            calls_back: { with: fn_, context: user_param, times: many, runs_in: Port },
        },
        /// Removes a receive callback. A burst on another thread may still be in it.
        ///
        /// Every failure in DPDK 25.11.3's `rte_ethdev.c` is the caller's: a port or queue that
        /// does not exist, a callback not in the queue's list (`-EINVAL`), or a library built
        /// without callbacks (`-ENOTSUP`), which could not have added one. None is the
        /// machine's, so no test may ask for one.
        rte_eth_remove_rx_callback: {
            signature: unsafe extern "C" fn(port_id: u16, queue_id: u16, user_cb: *const abi::rte_eth_rxtx_callback) -> c_int,
            fails: { code: negated_errno }, misuse: [ENODEV, EINVAL, ENOTSUP],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true, undoes: true,
        },
        /// Removes a transmit callback. A burst on another thread may still be in it.
        ///
        /// Every failure in DPDK 25.11.3's `rte_ethdev.c` is the caller's: a port or queue that
        /// does not exist, a callback not in the queue's list (`-EINVAL`), or a library built
        /// without callbacks (`-ENOTSUP`), which could not have added one. None is the
        /// machine's, so no test may ask for one.
        rte_eth_remove_tx_callback: {
            signature: unsafe extern "C" fn(port_id: u16, queue_id: u16, user_cb: *const abi::rte_eth_rxtx_callback) -> c_int,
            fails: { code: negated_errno }, misuse: [ENODEV, EINVAL, ENOTSUP],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true, undoes: true,
        },
        /// Frees packets a queue has sent; it answers how many.
        rte_eth_tx_done_cleanup: {
            signature: unsafe extern "C" fn(port_id: u16, queue_id: u16, free_cnt: u32) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true,
        },

        // Receive interrupts, and time.

        /// Turns a queue's receive interrupt on.
        rte_eth_dev_rx_intr_enable: {
            signature: unsafe extern "C" fn(port_id: u16, queue_id: u16) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false,
        },
        /// Turns a queue's receive interrupt off.
        rte_eth_dev_rx_intr_disable: {
            signature: unsafe extern "C" fn(port_id: u16, queue_id: u16) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false,
        },
        /// Adds a queue's interrupt to an epoll instance, or takes it out.
        rte_eth_dev_rx_intr_ctl_q: {
            signature: unsafe extern "C" fn(port_id: u16, queue_id: u16, epfd: c_int, op: c_int, data: *mut c_void) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP], misuse: [ENODEV, EINVAL, EEXIST, ENOENT],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true, refused_writes: nothing,
        },
        /// The descriptor of a queue's interrupt; -1 for none, with no reason.
        rte_eth_dev_rx_intr_ctl_q_get_fd: {
            signature: unsafe extern "C" fn(port_id: u16, queue_id: u16) -> c_int,
            fails: { sentinel: -1, code: none }, environmental: [FAILED],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false,
        },
        /// The device's clock, in its own ticks. DPDK may change or remove this function in
        /// any release, so a table holds it as `Option<_>`.
        rte_eth_read_clock: {
            signature: unsafe extern "C" fn(port_id: u16, clock: *mut u64) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP], misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", optional: true, on: port_id, dispatches: none, moves_ownership: false, refused_writes: nothing,
        },
        /// Turns timestamping of time-protocol packets on.
        rte_eth_timesync_enable: {
            signature: unsafe extern "C" fn(port_id: u16) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false,
        },
        /// Turns it off.
        rte_eth_timesync_disable: {
            signature: unsafe extern "C" fn(port_id: u16) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false,
        },
        /// Reads the device's time.
        rte_eth_timesync_read_time: {
            signature: unsafe extern "C" fn(port_id: u16, time: *mut abi::timespec) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false, refused_writes: nothing,
        },
        /// Sets the device's time.
        rte_eth_timesync_write_time: {
            signature: unsafe extern "C" fn(port_id: u16, time: *const abi::timespec) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false,
        },
        /// Moves the device's time by `delta` nanoseconds.
        rte_eth_timesync_adjust_time: {
            signature: unsafe extern "C" fn(port_id: u16, delta: i64) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false,
        },
        /// Changes the rate of the device's clock. DPDK may change or remove this function in
        /// any release, so a table holds it as `Option<_>`.
        rte_eth_timesync_adjust_freq: {
            signature: unsafe extern "C" fn(port_id: u16, ppm: i64) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EIO], misuse: [ENODEV],
            from: "librte_ethdev.so.26", optional: true, on: port_id, dispatches: none, moves_ownership: false,
        },
        /// The time the last time-protocol packet was received; `EINVAL` says "none yet".
        rte_eth_timesync_read_rx_timestamp: {
            signature: unsafe extern "C" fn(port_id: u16, timestamp: *mut abi::timespec, flags: u32) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EINVAL, EIO], misuse: [ENODEV],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false, refused_writes: nothing,
        },
        /// The time the last time-protocol packet was sent; `EINVAL` says "none yet".
        rte_eth_timesync_read_tx_timestamp: {
            signature: unsafe extern "C" fn(port_id: u16, timestamp: *mut abi::timespec) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOTSUP, EINVAL, EIO], misuse: [ENODEV],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false, refused_writes: nothing,
        },

        // Flow rules. A real failure fills `error` in; a call a test refused never reaches
        // DPDK and leaves it as it was.

        /// Checks a flow rule without making it.
        ///
        /// # Safety
        ///
        /// The C function's contract; `error` starts as `rte_flow_error::default()`, and the
        /// caller is ready for its message to be null after a failure.
        rte_flow_validate: {
            signature: unsafe extern "C" fn(port_id: u16, attr: *const abi::rte_flow_attr, pattern: *const abi::rte_flow_item, actions: *const abi::rte_flow_action, error: *mut abi::rte_flow_error) -> c_int,
            fails: { code: negated_errno }, environmental: FLOW, misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: false, refused_writes: nothing,
        },
        /// Makes a flow rule. A null answer leaves the reason in `rte_errno`.
        ///
        /// # Safety
        ///
        /// As `rte_flow_validate`.
        rte_flow_create: {
            signature: unsafe extern "C" fn(port_id: u16, attr: *const abi::rte_flow_attr, pattern: *const abi::rte_flow_item, actions: *const abi::rte_flow_action, error: *mut abi::rte_flow_error) -> *mut abi::rte_flow,
            fails: { sentinel: NULL, code: { library: per_lcore__rte_errno } },
            environmental: FLOW, misuse: [ENODEV, EINVAL],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true, refused_writes: nothing,
        },
        /// Removes a flow rule.
        ///
        /// DPDK 25.11.3's `rte_flow.c` answers `-ENOSYS` for a driver with no flow rules, before
        /// anything is touched; otherwise the answer and `error` are the driver's own. The
        /// header says a rule others depend on may fail to be removed; whether a rule a driver
        /// failed on still stands is the driver's to say, and a refusal could not stand for
        /// both. So no test may ask for a failure.
        ///
        /// # Safety
        ///
        /// As `rte_flow_validate`; `flow` is a rule of this port, not used again after
        /// success.
        rte_flow_destroy: {
            signature: unsafe extern "C" fn(port_id: u16, flow: *mut abi::rte_flow, error: *mut abi::rte_flow_error) -> c_int,
            fails: { code: negated_errno }, misuse: [ENODEV, EINVAL, ENOSYS],
            from: "librte_ethdev.so.26", on: flow, moves_ownership: true, undoes: true,
        },
        /// Removes every flow rule of a port.
        ///
        /// As `rte_flow_destroy`: a driver that fails part way has removed some rules and not
        /// others, the header says so ("in the unlikely event of failure, handles are still
        /// considered destroyed"), and no test may ask for a failure.
        ///
        /// # Safety
        ///
        /// As `rte_flow_validate`; no rule of the port is used again after success.
        rte_flow_flush: {
            signature: unsafe extern "C" fn(port_id: u16, error: *mut abi::rte_flow_error) -> c_int,
            fails: { code: negated_errno }, misuse: [ENODEV, EINVAL, ENOSYS],
            from: "librte_ethdev.so.26", on: port_id, dispatches: none, moves_ownership: true, undoes: true,
        },
    },
    calls: {
        /// Receives up to `pkts.len()` packets from a queue: the header's `rte_eth_rx_burst`.
        /// It answers how many, and those are the caller's. A refusal answers 0.
        ///
        /// # Safety
        ///
        /// The EAL was started in this process and the table is this world's. `port` is
        /// started and `queue` was set up on it: nothing checks either, and a burst on a queue
        /// that was never set up is a crash. One thread at a time uses the queue, and no
        /// thread starts, stops, configures or closes the port while the call runs.
        rx_burst: {
            signature: unsafe fn(port: u16, queue: u16, pkts: &mut [*mut abi::rte_mbuf]) -> u16,
            fails: { count: 0 }, environmental: [FAILED],
            on: port, dispatches: Port, moves_ownership: true,
            uses: {
                rte_eth_fp_ops: { required: true },
                rte_eth_call_rx_callbacks: { required: true, after_handover: true },
            },
            body: inline::rx_burst, runs_library: true,
        },
        /// Sends packets on a queue: the header's `rte_eth_tx_burst`. It answers how many the
        /// port took, from the front; the rest stay the caller's. A refusal answers 0.
        ///
        /// # Safety
        ///
        /// As `rx_burst`, for a transmit queue; each packet is the caller's own. No transmit
        /// callback on the queue frees packets: the answer could not say which.
        tx_burst: {
            signature: unsafe fn(port: u16, queue: u16, pkts: &mut [*mut abi::rte_mbuf]) -> u16,
            fails: { count: 0 }, environmental: [FAILED],
            on: port, dispatches: Port, moves_ownership: true,
            uses: {
                rte_eth_fp_ops: { required: true },
                rte_eth_call_tx_callbacks: { required: true, after_handover: false },
            },
            body: inline::tx_burst, runs_library: true,
        },
        /// Takes `pkts.len()` packets from a pool, each reset: the header's
        /// `rte_pktmbuf_alloc_bulk`. All or none: 0, or a negated errno with none taken.
        ///
        /// # Safety
        ///
        /// `lcore` is the calling thread's own handle, and `pool` is a live pool of packets
        /// of this process's DPDK.
        alloc_bulk: {
            signature: unsafe fn(lcore: &ThreadLocal<'_, c_uint>, pool: *mut abi::rte_mempool, pkts: &mut [*mut abi::rte_mbuf]) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOBUFS, ENOENT],
            on: pool, moves_ownership: true,
            uses: { rte_mempool_ops_table: { required: true } },
            body: inline::alloc_bulk, runs_library: true,
        },
    },
}
