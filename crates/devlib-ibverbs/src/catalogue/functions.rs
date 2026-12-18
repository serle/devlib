//! The first half of the entries: the exported functions, with the block's own keys. The
//! macro here opens the one `catalogue!` block, and the provider's slots and the library's
//! inline calls are handed to it.

/// Writes the family's catalogue: the keys and functions below, then what it is given.
macro_rules! catalogue_with {
    ($($rest:tt)*) => {
        devlib::catalogue! {
            // SAFETY: every function's signature is the one `infiniband/verbs.h` declares for the
            // exported symbol (not for the header's macro of the same name), and every slot's is its
            // field's; every node is the symbol's default version in rdma-core's `libibverbs.map`; and
            // every failure is as the function's man page and `libibverbs/verbs.c`, `device.c` say.
            unsafe library: Ibverbs,
            file: "libibverbs.so.1",
            codes: crate::codes,
            dispatchers: {
                // No function is called: a request's `wr_id` comes back in a record `poll_cq` reads.
                // A queue pair destroyed with requests out answers nothing for them.
                Cq: { handle: abi::ibv_cq, delivery: polled, thread: caller, at_destroy: never },
            },
            functions: {
                /// Lists the RDMA devices: a null-terminated array, and its length through
                /// `num_devices` where that is not null. Null on failure, with `errno` set.
                ///
                /// # Safety
                ///
                /// `num_devices` is null or valid for a write. The array is freed once, with
                /// `ibv_free_device_list`, after which no device of it that was not opened is used.
                ibv_get_device_list: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(num_devices: *mut c_int) -> *mut *mut abi::ibv_device,
                    fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM, ENOSYS], on: none,
                    moves_ownership: true,
                    // device.c stores 0 before anything can fail
                    refused_writes: { num_devices: zero },
                },

                /// Frees an array `ibv_get_device_list` answered.
                ///
                /// # Safety
                ///
                /// `list` came from `ibv_get_device_list` and is not used again; nor is any device of
                /// it that was not opened.
                ibv_free_device_list: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(list: *mut *mut abi::ibv_device),
                    fails: never, on: list, moves_ownership: true, undoes: true,
                },

                /// The device's kernel name (`mlx5_0`), a C string the device owns.
                ///
                /// # Safety
                ///
                /// `device` is of a list not yet freed, or of an open context.
                ibv_get_device_name: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(device: *mut abi::ibv_device) -> *const c_char,
                    fails: never, on: device, moves_ownership: false,
                },

                /// The device's node GUID, big-endian; 0 where it cannot be read.
                ///
                /// # Safety
                ///
                /// `device` is of a list not yet freed, or of an open context.
                ibv_get_device_guid: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(device: *mut abi::ibv_device) -> abi::__be64,
                    fails: never, on: device, moves_ownership: false,
                },

                /// Opens a device. Null on failure, with `errno` set.
                ///
                /// # Safety
                ///
                /// `device` is of a list not yet freed. The context is closed once, with
                /// `ibv_close_device`, after everything created on it is destroyed.
                ibv_open_device: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(device: *mut abi::ibv_device) -> *mut abi::ibv_context,
                    fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM, EACCES, ENODEV],
                    on: device, moves_ownership: true,
                },

                /// Closes a context. 0, or -1.
                ///
                /// # Safety
                ///
                /// `context` came from `ibv_open_device`, everything created on it is destroyed, and
                /// it is not used again.
                ibv_close_device: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(context: *mut abi::ibv_context) -> c_int,
                    fails: { sentinel: -1, code: errno }, on: context, moves_ownership: true, undoes: true,
                },

                /// What the device can do, stored through `device_attr`. 0, or the `errno` value.
                ibv_query_device: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        context: *mut abi::ibv_context, device_attr: *mut abi::ibv_device_attr,
                    ) -> c_int,
                    fails: { code: returned }, environmental: [EIO], on: context, moves_ownership: false,
                    // cmd.c returns the command's failure before it copies anything out
                    refused_writes: nothing,
                },

                /// One entry of a port's GID table, stored through `gid`. 0, or -1: the library
                /// promises no reason, and `errno` holds whatever the last system call left. An
                /// entry that holds nothing is 0 with a GID of all zeros (`_ibv_query_gid_ex` says
                /// `ENODATA` for it); an index past the table, or a port the device lacks, is -1
                /// with `gid` untouched.
                ibv_query_gid: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        context: *mut abi::ibv_context, port_num: u8, index: c_int, gid: *mut abi::ibv_gid,
                    ) -> c_int,
                    // verbs.c: `if (ret == ENODATA) { memset(gid, 0, ..); return 0; } if (ret) return -1;`
                    fails: { sentinel: -1, code: none }, environmental: [FAILED],
                    on: context, moves_ownership: false, refused_writes: nothing,
                },

                /// Allocates a protection domain. Null on failure, with `errno` set.
                ///
                /// # Safety
                ///
                /// `context` is open. The domain is freed once, with `ibv_dealloc_pd`, after
                /// everything created in it is destroyed.
                ibv_alloc_pd: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(context: *mut abi::ibv_context) -> *mut abi::ibv_pd,
                    fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM, EIO], on: context,
                    moves_ownership: true,
                },

                /// Frees a protection domain. 0, or the `errno` value.
                ///
                /// # Safety
                ///
                /// `pd` came from `ibv_alloc_pd`, everything created in it is destroyed, and it is
                /// not used again.
                ibv_dealloc_pd: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(pd: *mut abi::ibv_pd) -> c_int,
                    fails: { code: returned }, misuse: [EBUSY, EINVAL], on: pd, moves_ownership: true,
                    undoes: true,
                },

                /// Registers `length` bytes at `addr` in `pd`, with the `ibv_access_flags` of
                /// `access`: the pages are pinned, and the region's keys name them to the device. Null
                /// on failure, with `errno` set.
                ///
                /// This is the exported function, which drops the flags only a newer kernel knows
                /// (`RELAXED_ORDERING` and the rest of the optional range) where the kernel lacks
                /// them. The header's macro of the same name calls `ibv_reg_mr_iova2` when one of
                /// those is set: so does a caller here.
                ///
                /// # Safety
                ///
                /// `pd` is live. The bytes stay mapped until the region is deregistered, once, with
                /// `ibv_dereg_mr`; with a write flag set, the device may write them at any time until
                /// then.
                ibv_reg_mr: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        pd: *mut abi::ibv_pd, addr: *mut c_void, length: usize, access: c_int,
                    ) -> *mut abi::ibv_mr,
                    fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM, EIO],
                    misuse: [EINVAL, EFAULT], on: pd, moves_ownership: true,
                    // a refusal registers nothing, so nothing is written to the bytes
                    refused_writes: nothing,
                },

                /// Registers `length` bytes at `addr` in `pd`, named to the device by addresses
                /// starting at `iova`, with any `ibv_access_flags`. Null on failure, with `errno` set.
                ///
                /// # Safety
                ///
                /// As `ibv_reg_mr`.
                ibv_reg_mr_iova2: {
                    node: "IBVERBS_1.8",
                    signature: unsafe extern "C" fn(
                        pd: *mut abi::ibv_pd, addr: *mut c_void, length: usize, iova: u64, access: c_uint,
                    ) -> *mut abi::ibv_mr,
                    fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM, EIO],
                    misuse: [EINVAL, EFAULT, EOPNOTSUPP], on: pd, moves_ownership: true,
                    refused_writes: nothing,
                },

                /// Registers `length` bytes at `offset` of the dma-buf `fd` in `pd`: memory another
                /// device owns, a GPU's say. Null on failure, with `errno` set.
                ///
                /// # Safety
                ///
                /// `pd` is live, and `fd` is a dma-buf that stays open until the region is
                /// deregistered, once, with `ibv_dereg_mr`.
                ibv_reg_dmabuf_mr: {
                    node: "IBVERBS_1.12",
                    signature: unsafe extern "C" fn(
                        pd: *mut abi::ibv_pd, offset: u64, length: usize, iova: u64, fd: c_int,
                        access: c_int,
                    ) -> *mut abi::ibv_mr,
                    fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM, EIO, EOPNOTSUPP],
                    misuse: [EINVAL, EBADF], on: pd, moves_ownership: true,
                    takes: { arg: fd, when: never },
                },

                /// Deregisters a region: its pages are unpinned and its keys die. 0, or the `errno`
                /// value.
                ///
                /// # Safety
                ///
                /// `mr` came from a registration, no work request in flight names it, and it is not
                /// used again.
                ibv_dereg_mr: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(mr: *mut abi::ibv_mr) -> c_int,
                    fails: { code: returned },
                    // a memory window still bound to the region
                    observed: [EBUSY], misuse: [EINVAL], on: mr, moves_ownership: true, undoes: true,
                },

                /// A port's attributes as binaries built before rdma-core 25 know them, stored through
                /// `port_attr`: every field up to `flags`. 0, or the `errno` value.
                ///
                /// This is the exported function. The header's macro of the same name calls the
                /// context's own `query_port` where it has one, which fills the whole structure:
                /// `port_attr` does the same.
                ///
                /// # Safety
                ///
                /// `context` is open, and `port_attr` is valid for a write of an `ibv_port_attr`.
                ibv_query_port: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        context: *mut abi::ibv_context, port_num: u8,
                        port_attr: *mut abi::_compat_ibv_port_attr,
                    ) -> c_int,
                    fails: { code: returned }, environmental: [EIO], misuse: [EINVAL], on: context,
                    moves_ownership: false, refused_writes: nothing,
                },

                /// One entry of a port's partition key table, stored through `pkey` in network byte
                /// order. 0, or -1: the man page promises no reason.
                ibv_query_pkey: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        context: *mut abi::ibv_context, port_num: u8, index: c_int, pkey: *mut abi::__be16,
                    ) -> c_int,
                    fails: { sentinel: -1, code: none }, environmental: [FAILED], on: context,
                    moves_ownership: false, refused_writes: nothing,
                },

                /// The index of `pkey` in a port's partition key table, or -1 where the table lacks it.
                ibv_get_pkey_index: {
                    node: "IBVERBS_1.5",
                    signature: unsafe extern "C" fn(
                        context: *mut abi::ibv_context, port_num: u8, pkey: abi::__be16,
                    ) -> c_int,
                    fails: { sentinel: -1, code: none }, environmental: [FAILED], on: context,
                    moves_ownership: false,
                },

                /// One entry of a port's GID table with its type and network interface, stored
                /// through `entry`: what the header's `ibv_query_gid_ex` calls, with the entry's size.
                /// 0, or the `errno` value; `ENODATA` for an index inside the table that holds nothing.
                ///
                /// # Safety
                ///
                /// `context` is open, and `entry` is valid for a write of `entry_size` bytes.
                _ibv_query_gid_ex: {
                    node: "IBVERBS_1.11",
                    signature: unsafe extern "C" fn(
                        context: *mut abi::ibv_context, port_num: u32, gid_index: u32,
                        entry: *mut abi::ibv_gid_entry, flags: u32, entry_size: usize,
                    ) -> c_int,
                    fails: { code: returned }, environmental: [EIO], misuse: [EINVAL, ENODATA],
                    on: context, moves_ownership: false, refused_writes: nothing,
                },

                /// Makes registered memory safe to use in a parent that forks: every later
                /// registration is kept out of the child. 0, or the `errno` value; `EINVAL` once
                /// memory was registered. Not needed where `ibv_is_fork_initialized` answers
                /// `UNNEEDED`.
                ///
                /// # Safety
                ///
                /// Called before anything else of the library.
                ibv_fork_init: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn() -> c_int,
                    fails: { code: returned }, environmental: [ENOMEM, ENOSYS], misuse: [EINVAL],
                    on: none, moves_ownership: false,
                },

                /// Whether registered memory survives a fork in the parent: `ibv_fork_init` was
                /// called, was not, or the kernel makes it unnecessary.
                ibv_is_fork_initialized: {
                    node: "IBVERBS_1.13",
                    signature: unsafe extern "C" fn() -> abi::ibv_fork_status,
                    fails: never, on: none, moves_ownership: false,
                },

                /// Waits for the context's next asynchronous event and stores it through `event`. 0,
                /// or -1 with `errno` as the read of `context.async_fd` left it (the man page promises
                /// no reason; the library makes that one call): `EAGAIN` on a file set non-blocking where
                /// no event waits, `EIO` where the device is gone.
                ///
                /// # Safety
                ///
                /// `context` is open and `event` is valid for a write. Each event answered is
                /// acknowledged once, with `ibv_ack_async_event`: destroying what it names waits for
                /// that.
                ibv_get_async_event: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        context: *mut abi::ibv_context, event: *mut abi::ibv_async_event,
                    ) -> c_int,
                    fails: { sentinel: -1, code: errno }, environmental: [EAGAIN, EINTR, EIO], on: context,
                    moves_ownership: true, refused_writes: nothing, may_wait: { fd: "context.async_fd" },
                },

                /// Acknowledges an event `ibv_get_async_event` answered.
                ///
                /// # Safety
                ///
                /// `event` holds an event not yet acknowledged, and what it names is not destroyed.
                ibv_ack_async_event: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(event: *mut abi::ibv_async_event),
                    fails: never, on: event, moves_ownership: true,
                },

                /// Creates a completion channel. Null on failure, with `errno` set.
                ///
                /// # Safety
                ///
                /// `context` is open. The channel is destroyed once, with `ibv_destroy_comp_channel`,
                /// after every completion queue attached to it.
                ibv_create_comp_channel: {
                    node: "IBVERBS_1.0",
                    signature: unsafe extern "C" fn(
                        context: *mut abi::ibv_context,
                    ) -> *mut abi::ibv_comp_channel,
                    fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM, EMFILE], on: context,
                    moves_ownership: true,
                },

                /// Destroys a completion channel. 0, or the `errno` value; `EBUSY` while a completion
                /// queue is attached.
                ///
                /// # Safety
                ///
                /// `channel` came from `ibv_create_comp_channel` and is not used again.
                ibv_destroy_comp_channel: {
                    node: "IBVERBS_1.0",
                    signature: unsafe extern "C" fn(channel: *mut abi::ibv_comp_channel) -> c_int,
                    fails: { code: returned }, observed: [EBUSY], misuse: [EINVAL], on: channel,
                    moves_ownership: true, undoes: true,
                },

                /// Creates a completion queue of at least `cqe` entries, whose events arrive on
                /// `channel` where that is not null. Null on failure, with `errno` set.
                ///
                /// # Safety
                ///
                /// `context` is open; `channel` is null or a live channel of it. The queue is
                /// destroyed once, with `ibv_destroy_cq`, after every queue pair that names it.
                ibv_create_cq: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        context: *mut abi::ibv_context, cqe: c_int, cq_context: *mut c_void,
                        channel: *mut abi::ibv_comp_channel, comp_vector: c_int,
                    ) -> *mut abi::ibv_cq,
                    fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM, EIO],
                    misuse: [EINVAL], on: context, moves_ownership: true, refused_writes: nothing,
                },

                /// Resizes a completion queue to at least `cqe` entries. 0, or the `errno` value.
                ///
                /// # Safety
                ///
                /// `cq` is live, and no other thread polls it meanwhile.
                ibv_resize_cq: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(cq: *mut abi::ibv_cq, cqe: c_int) -> c_int,
                    fails: { code: returned }, environmental: [ENOMEM], misuse: [EINVAL, EOPNOTSUPP],
                    on: cq, moves_ownership: false, dispatches: none,
                },

                /// Destroys a completion queue, waiting until every event it was given is
                /// acknowledged. 0, or the `errno` value; `EBUSY` while a queue pair names it. The
                /// kernel then still holds the queue; mlx5 has touched nothing, irdma has already
                /// destroyed the queue's lock and freed what a resize left: destroy it again, and
                /// use it for nothing else.
                ///
                /// # Safety
                ///
                /// `cq` came from `ibv_create_cq` and is not used again.
                ibv_destroy_cq: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(cq: *mut abi::ibv_cq) -> c_int,
                    fails: { code: returned }, observed: [EBUSY], misuse: [EINVAL], on: cq, dispatches: none,
                    moves_ownership: true, undoes: true, may_wait: true,
                },

                /// Waits for the channel's next completion event, and stores the queue it is for and
                /// that queue's word. 0, or -1: the man page promises no reason. On a file set
                /// non-blocking (`channel.fd`), -1 also says that no event waits.
                ///
                /// # Safety
                ///
                /// `channel` is live, and `cq` and `cq_context` are valid for a write. Each event
                /// answered is acknowledged, with `ibv_ack_cq_events`: destroying the queue waits
                /// for that.
                ibv_get_cq_event: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        channel: *mut abi::ibv_comp_channel, cq: *mut *mut abi::ibv_cq,
                        cq_context: *mut *mut c_void,
                    ) -> c_int,
                    fails: { sentinel: -1, code: none }, environmental: [FAILED], on: channel,
                    moves_ownership: true, refused_writes: nothing, may_wait: { fd: "channel.fd" },
                },

                /// Acknowledges `nevents` events `ibv_get_cq_event` answered for `cq`. It takes the
                /// queue's lock, so events are best acknowledged several at once.
                ///
                /// # Safety
                ///
                /// `cq` is live and was answered at least `nevents` events not yet acknowledged.
                ibv_ack_cq_events: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(cq: *mut abi::ibv_cq, nevents: c_uint),
                    fails: never, on: cq, moves_ownership: true, dispatches: none,
                },

                /// Creates a shared receive queue in `pd`, and stores what was granted in the
                /// attributes. Null on failure, with `errno` set.
                ///
                /// # Safety
                ///
                /// `pd` is live and `srq_init_attr` is valid for reads and writes. The queue is
                /// destroyed once, with `ibv_destroy_srq`, after every queue pair that names it.
                ibv_create_srq: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        pd: *mut abi::ibv_pd, srq_init_attr: *mut abi::ibv_srq_init_attr,
                    ) -> *mut abi::ibv_srq,
                    fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM, EIO],
                    misuse: [EINVAL], on: pd, moves_ownership: true, refused_writes: nothing,
                },

                /// Sets the attributes of a shared receive queue that `srq_attr_mask` names
                /// (`ibv_srq_attr_mask`). 0, or the `errno` value.
                ///
                /// # Safety
                ///
                /// `srq` is live and `srq_attr` is valid for a read.
                ibv_modify_srq: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        srq: *mut abi::ibv_srq, srq_attr: *mut abi::ibv_srq_attr, srq_attr_mask: c_int,
                    ) -> c_int,
                    fails: { code: returned }, environmental: [ENOMEM, EIO],
                    misuse: [EINVAL, EOPNOTSUPP], on: srq, moves_ownership: false,
                    refused_writes: nothing,
                },

                /// A shared receive queue's attributes, stored through `srq_attr`. 0, or the `errno`
                /// value.
                ibv_query_srq: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        srq: *mut abi::ibv_srq, srq_attr: *mut abi::ibv_srq_attr,
                    ) -> c_int,
                    fails: { code: returned }, environmental: [EIO], on: srq, moves_ownership: false,
                    refused_writes: nothing,
                },

                /// Destroys a shared receive queue, waiting until every event it was given is
                /// acknowledged. 0, or the `errno` value; `EBUSY` while a queue pair names it. The
                /// kernel then still holds the queue; mlx5 has touched nothing, irdma has already
                /// destroyed the queue's lock and freed what a resize left: destroy it again, and
                /// use it for nothing else.
                ///
                /// # Safety
                ///
                /// `srq` came from `ibv_create_srq` and is not used again.
                ibv_destroy_srq: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(srq: *mut abi::ibv_srq) -> c_int,
                    fails: { code: returned }, observed: [EBUSY], misuse: [EINVAL], on: srq,
                    moves_ownership: true, undoes: true, may_wait: true,
                },

                /// Creates a queue pair in `pd`, in the reset state, and stores what was granted in
                /// the attributes' `cap`. Null on failure, with `errno` set.
                ///
                /// # Safety
                ///
                /// `pd` is live, `qp_init_attr` is valid for reads and writes, and the queues it
                /// names are live and of `pd`'s device. The pair is destroyed once, with
                /// `ibv_destroy_qp`, before those queues are.
                ibv_create_qp: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        pd: *mut abi::ibv_pd, qp_init_attr: *mut abi::ibv_qp_init_attr,
                    ) -> *mut abi::ibv_qp,
                    fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM, EIO],
                    misuse: [EINVAL, EPERM, EOPNOTSUPP], on: pd, moves_ownership: true,
                    refused_writes: nothing,
                },

                /// Sets the attributes of a queue pair that `attr_mask` names (`ibv_qp_attr_mask`):
                /// how a pair is moved from state to state. 0, or the `errno` value. A failed modify
                /// may leave the pair in another state: a query says which.
                ///
                /// # Safety
                ///
                /// `qp` is live and `attr` is valid for a read.
                ibv_modify_qp: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        qp: *mut abi::ibv_qp, attr: *mut abi::ibv_qp_attr, attr_mask: c_int,
                    ) -> c_int,
                    fails: { code: returned }, environmental: [ENOMEM, EIO, ETIMEDOUT],
                    misuse: [EINVAL, EOPNOTSUPP], on: qp, moves_ownership: false,
                    refused_writes: nothing,
                },

                /// The attributes of a queue pair that `attr_mask` names, stored through `attr`, and
                /// what it was created with through `init_attr`. 0, or the `errno` value.
                ibv_query_qp: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        qp: *mut abi::ibv_qp, attr: *mut abi::ibv_qp_attr, attr_mask: c_int,
                        init_attr: *mut abi::ibv_qp_init_attr,
                    ) -> c_int,
                    fails: { code: returned }, environmental: [ENOMEM, EIO], on: qp,
                    moves_ownership: false, refused_writes: nothing,
                },

                /// Destroys a queue pair, waiting until every event it was given is acknowledged:
                /// requests still posted are dropped with no completion. 0, or the `errno` value: the
                /// kernel answers `EBUSY`, and keeps the pair, while a multicast group is attached.
                ///
                /// # Safety
                ///
                /// `qp` came from `ibv_create_qp` and is not used again.
                ibv_destroy_qp: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(qp: *mut abi::ibv_qp) -> c_int,
                    fails: { code: returned }, observed: [EBUSY], misuse: [EINVAL], on: qp,
                    moves_ownership: true, undoes: true, may_wait: true,
                },

                /// Creates an address handle in `pd`: the path a datagram send names. Null on
                /// failure, with `errno` set; `ENETUNREACH` where the host has no route from the
                /// local address to the peer's, which a RoCE path is resolved by.
                ///
                /// # Safety
                ///
                /// `pd` is live and `attr` is valid for a read. The handle is destroyed once, with
                /// `ibv_destroy_ah`, after every request that names it has completed.
                ibv_create_ah: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(
                        pd: *mut abi::ibv_pd, attr: *mut abi::ibv_ah_attr,
                    ) -> *mut abi::ibv_ah,
                    fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM, EIO, ETIMEDOUT],
                    observed: [ENETUNREACH], misuse: [EINVAL], on: pd, moves_ownership: true,
                    refused_writes: nothing,
                },

                /// Destroys an address handle. 0, or the `errno` value.
                ///
                /// # Safety
                ///
                /// `ah` came from `ibv_create_ah`, no request in flight names it, and it is not used
                /// again.
                ibv_destroy_ah: {
                    node: "IBVERBS_1.1",
                    signature: unsafe extern "C" fn(ah: *mut abi::ibv_ah) -> c_int,
                    fails: { code: returned }, misuse: [EINVAL], on: ah, moves_ownership: true,
                    undoes: true,
                },
            },
            $($rest)*
        }
    };
}
