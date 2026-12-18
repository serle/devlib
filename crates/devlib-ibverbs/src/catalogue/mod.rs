//! libibverbs' entries: the devices and their ports, protection domains and memory
//! registrations, completion channels and queues, queue pairs, shared receive queues, address
//! handles, events, and the data path a provider keeps in each open device.
//!
//! The rows come in two files, this one and `functions.rs`, which holds the exported functions
//! and the block's own keys.

use core::ffi::{c_char, c_int, c_uint, c_void};

use crate::library::Ibverbs;
use crate::{abi, inline};

#[macro_use]
mod functions;

catalogue_with! {
    slots: [
        // The provider's data path, in every open device: what the header's inline
        // `ibv_post_send`, `ibv_post_recv`, `ibv_post_srq_recv`, `ibv_poll_cq` and
        // `ibv_req_notify_cq` call.
        {
            handle: *mut abi::ibv_context,
            table: abi::ibv_context_ops,
            read: crate::slots::ops,
            entries: {
                /// Posts a chain of send requests to a queue pair: the header's
                /// `ibv_post_send`. 0, or the `errno` value, with the first request that was
                /// not posted stored through `bad_wr`; those before it were.
                ///
                /// # Safety
                ///
                /// `qp` is live and of the context the table was read for. The chain is valid
                /// for reads, and each piece of memory it names stays registered, mapped and
                /// (for a receive or a read into it) unread until its request completes.
                /// `bad_wr` is valid for a write.
                post_send: {
                    signature: unsafe extern "C" fn(
                        qp: *mut abi::ibv_qp, wr: *mut abi::ibv_send_wr,
                        bad_wr: *mut *mut abi::ibv_send_wr,
                    ) -> c_int,
                    fails: { code: returned }, environmental: [ENOMEM],
                    misuse: [EINVAL, EFAULT, EOPNOTSUPP], on: qp, moves_ownership: true,
                    // a refusal is the failure at the chain's first request
                    refused_writes: { bad_wr: wr },
                    // The request itself is copied during the call: what is lent is the memory
                    // its `sg_list` names.
                    lends: { memory: [wr], context: wr.wr_id, until: { row: poll_cq, in: wc.wr_id }, refused: handed_back },
                },

                /// Posts a chain of receive requests to a queue pair: the header's
                /// `ibv_post_recv`. 0, or the `errno` value, with the first request that was
                /// not posted stored through `bad_wr`.
                ///
                /// # Safety
                ///
                /// As `post_send`: the device writes each request's memory at any time until
                /// the request completes.
                post_recv: {
                    signature: unsafe extern "C" fn(
                        qp: *mut abi::ibv_qp, wr: *mut abi::ibv_recv_wr,
                        bad_wr: *mut *mut abi::ibv_recv_wr,
                    ) -> c_int,
                    fails: { code: returned }, environmental: [ENOMEM], misuse: [EINVAL, EFAULT],
                    on: qp, moves_ownership: true, refused_writes: { bad_wr: wr },
                    // The request itself is copied during the call: what is lent is the memory
                    // its `sg_list` names.
                    lends: { memory: [wr], context: wr.wr_id, until: { row: poll_cq, in: wc.wr_id }, refused: handed_back },
                },

                /// Posts a chain of receive requests to a shared receive queue: the header's
                /// `ibv_post_srq_recv`. 0, or the `errno` value, with the first request that
                /// was not posted stored through `bad_recv_wr`.
                ///
                /// # Safety
                ///
                /// As `post_recv`, for a live shared receive queue of the table's context.
                post_srq_recv: {
                    signature: unsafe extern "C" fn(
                        srq: *mut abi::ibv_srq, recv_wr: *mut abi::ibv_recv_wr,
                        bad_recv_wr: *mut *mut abi::ibv_recv_wr,
                    ) -> c_int,
                    fails: { code: returned }, environmental: [ENOMEM], misuse: [EINVAL, EFAULT],
                    on: srq, moves_ownership: true, refused_writes: { bad_recv_wr: recv_wr },
                    lends: { memory: [recv_wr], context: recv_wr.wr_id, until: { row: poll_cq, in: wc.wr_id }, refused: handed_back },
                },

                /// Takes up to `num_entries` completions from a queue: the header's
                /// `ibv_poll_cq`. It answers how many, stored from `wc` on; fewer than asked
                /// for says the queue is empty. Negative on failure: a negated `errno` value,
                /// or a bare -1 with no reason.
                ///
                /// # Safety
                ///
                /// `cq` is live and of the table's context, and `wc` is valid for a write of
                /// `num_entries` completions. One thread at a time polls a queue while it is
                /// resized.
                poll_cq: {
                    signature: unsafe extern "C" fn(
                        cq: *mut abi::ibv_cq, num_entries: c_int, wc: *mut abi::ibv_wc,
                    ) -> c_int,
                    fails: { sentinel: -1, code: negated_errno }, environmental: [FAILED],
                    misuse: [EINVAL], on: cq, moves_ownership: true, refused_writes: nothing, dispatches: Cq,
                    poll: { empty: 0 },
                },

                /// Asks for one event on the queue's channel at its next completion, or its
                /// next solicited one where `solicited_only` is not 0: the header's
                /// `ibv_req_notify_cq`. 0, or the `errno` value. Completions already in the
                /// queue raise no event: poll once more after asking.
                ///
                /// # Safety
                ///
                /// `cq` is live and of the table's context.
                req_notify_cq: {
                    signature: unsafe extern "C" fn(
                        cq: *mut abi::ibv_cq, solicited_only: c_int,
                    ) -> c_int,
                    fails: { code: returned }, environmental: [EIO], misuse: [EINVAL], on: cq, dispatches: none,
                    moves_ownership: false,
                },

                /// Allocates a memory window in `pd`: the header's `ibv_alloc_mw`. Null on
                /// failure, with the reason in `errno`. A provider without windows leaves the
                /// slot empty, where the header answers `EOPNOTSUPP`: a table holds it as
                /// `Option<_>` to ask.
                ///
                /// # Safety
                ///
                /// `pd` is live and of the table's context. The window is freed once, with
                /// `dealloc_mw`, before its domain.
                alloc_mw: {
                    signature: unsafe extern "C" fn(
                        pd: *mut abi::ibv_pd, r#type: abi::ibv_mw_type,
                    ) -> *mut abi::ibv_mw,
                    fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM],
                    misuse: [EINVAL, EOPNOTSUPP], on: pd, moves_ownership: true,
                    refused_writes: nothing,
                },

                /// Frees a memory window: the header's `ibv_dealloc_mw`. 0, or the `errno`
                /// value. A peer's request that names a bound window after this fails.
                ///
                /// # Safety
                ///
                /// `mw` came from `alloc_mw` on the table's context, no request in flight
                /// binds or invalidates it, and it is not used again.
                dealloc_mw: {
                    signature: unsafe extern "C" fn(mw: *mut abi::ibv_mw) -> c_int,
                    fails: { code: returned }, misuse: [EINVAL, EBUSY], on: mw,
                    moves_ownership: true, undoes: true,
                },
            },
        },
        // What the library added after the first ABI, in the structure every open device of
        // a current provider ends: read as the header's `verbs_get_ctx_op` reads it.
        {
            handle: *mut abi::ibv_context,
            table: abi::verbs_context,
            read: crate::slots::extended,
            entries: {
                /// A port's attributes, stored through `port_attr` up to `port_attr_len`
                /// bytes: what the header's `ibv_query_port` calls where the context has it.
                /// 0, or the `errno` value.
                ///
                /// # Safety
                ///
                /// `context` is the one the table was read for, and `port_attr` is valid for
                /// a write of `port_attr_len` bytes.
                query_port: {
                    signature: unsafe extern "C" fn(
                        context: *mut abi::ibv_context, port_num: u8,
                        port_attr: *mut abi::ibv_port_attr, port_attr_len: usize,
                    ) -> c_int,
                    fails: { code: returned }, environmental: [EIO], misuse: [EINVAL],
                    on: context, moves_ownership: false, refused_writes: nothing,
                },

                /// What the device can do beyond the first ABI, stored through `attr` up to
                /// `attr_size` bytes: what the header's `ibv_query_device_ex` calls. 0, or the
                /// `errno` value. The provider fills what it knows and leaves the rest as it
                /// was, so `attr` is zeroed first.
                ///
                /// # Safety
                ///
                /// `context` is the one the table was read for, `input` is null or valid for a
                /// read with `comp_mask` 0, and `attr` is valid for a write of `attr_size`
                /// bytes.
                query_device_ex: {
                    signature: unsafe extern "C" fn(
                        context: *mut abi::ibv_context, input: *const abi::ibv_query_device_ex_input,
                        attr: *mut abi::ibv_device_attr_ex, attr_size: usize,
                    ) -> c_int,
                    fails: { code: returned }, environmental: [EIO], misuse: [EINVAL, EOPNOTSUPP],
                    on: context, moves_ownership: false, refused_writes: nothing,
                },

                /// Advises the device of a coming use of ranges of registered memory: fault
                /// them in now, for reading or writing, and with `IBV_ADVISE_MR_FLAG_FLUSH`
                /// return only when that is done. For a region registered for on-demand paging;
                /// a provider without the advice answers `EOPNOTSUPP`. 0, or the `errno` value.
                ///
                /// # Safety
                ///
                /// `pd` is live and of the context the table was read for, and `sg_list` is
                /// valid for a read of `num_sges` entries, each a range of a region of `pd`.
                advise_mr: {
                    signature: unsafe extern "C" fn(
                        pd: *mut abi::ibv_pd, advice: abi::ibv_advise_mr_advice, flags: u32,
                        sg_list: *mut abi::ibv_sge, num_sges: u32,
                    ) -> c_int,
                    fails: { code: returned }, environmental: [ENOMEM],
                    misuse: [EINVAL, EFAULT, EOPNOTSUPP], on: pd, moves_ownership: false,
                    refused_writes: nothing,
                },

                /// Allocates `attr.length` bytes of the device's own memory: the header's
                /// `ibv_alloc_dm`. Null on failure, with the reason in `errno`: `ENOMEM` past
                /// what the device has free, `EINVAL` past `max_dm_size`. A provider without
                /// device memory leaves the slot empty, where the header answers `EOPNOTSUPP`.
                ///
                /// # Safety
                ///
                /// `context` is the one the table was read for, and `attr` is valid for a
                /// read. The memory is freed once, with `free_dm`.
                alloc_dm: {
                    signature: unsafe extern "C" fn(
                        context: *mut abi::ibv_context, attr: *mut abi::ibv_alloc_dm_attr,
                    ) -> *mut abi::ibv_dm,
                    fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM],
                    misuse: [EINVAL, EOPNOTSUPP], on: context, moves_ownership: true,
                    refused_writes: nothing,
                },

                /// Frees device memory: the header's `ibv_free_dm`. 0, or the `errno` value
                /// (`EBUSY` while a registration over it is live), and then the memory is as
                /// it was.
                ///
                /// # Safety
                ///
                /// `dm` is live, of the context the table was read for, and not used again
                /// on success.
                free_dm: {
                    signature: unsafe extern "C" fn(dm: *mut abi::ibv_dm) -> c_int,
                    fails: { code: returned }, misuse: [EBUSY, EINVAL], on: dm,
                    moves_ownership: true, undoes: true,
                },

                /// Registers `length` bytes of device memory from `dm_offset`, addressed from
                /// 0: the header's `ibv_reg_dm_mr`. `access` holds `IBV_ACCESS_ZERO_BASED`.
                /// Null on failure, with the reason in `errno`.
                ///
                /// # Safety
                ///
                /// `pd` and `dm` are live and of the table's context, and the range is inside
                /// the allocation. The registration is deregistered before the memory is
                /// freed.
                reg_dm_mr: {
                    signature: unsafe extern "C" fn(
                        pd: *mut abi::ibv_pd, dm: *mut abi::ibv_dm, dm_offset: u64,
                        length: usize, access: c_uint,
                    ) -> *mut abi::ibv_mr,
                    fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM],
                    misuse: [EINVAL, EOPNOTSUPP], on: pd, moves_ownership: true,
                    refused_writes: nothing,
                },
            },
        },
        // What device memory holds in itself: the copies between it and the host, which the
        // header's `ibv_memcpy_to_dm` and `ibv_memcpy_from_dm` call.
        {
            handle: *mut abi::ibv_dm,
            table: abi::ibv_dm,
            read: crate::slots::dm,
            entries: {
                /// Copies `length` bytes from `host_addr` into the memory at `dm_offset`: the
                /// header's `ibv_memcpy_to_dm`. 0, or the `errno` value. mlx5 refuses an offset
                /// or a length that is not a multiple of 4 with `EINVAL`.
                ///
                /// # Safety
                ///
                /// `dm` is the memory the table was read for, the range is inside it, and
                /// `host_addr` is valid for a read of `length` bytes.
                memcpy_to_dm: {
                    signature: unsafe extern "C" fn(
                        dm: *mut abi::ibv_dm, dm_offset: u64, host_addr: *const c_void,
                        length: usize,
                    ) -> c_int,
                    fails: { code: returned }, misuse: [EINVAL], on: dm, moves_ownership: false,
                },

                /// Copies `length` bytes of the memory at `dm_offset` to `host_addr`: the
                /// header's `ibv_memcpy_from_dm`. 0, or the `errno` value, as `memcpy_to_dm`.
                ///
                /// # Safety
                ///
                /// As `memcpy_to_dm`, with `host_addr` valid for a write of `length` bytes.
                memcpy_from_dm: {
                    signature: unsafe extern "C" fn(
                        host_addr: *mut c_void, dm: *mut abi::ibv_dm, dm_offset: u64,
                        length: usize,
                    ) -> c_int,
                    fails: { code: returned }, misuse: [EINVAL], on: dm, moves_ownership: false,
                    refused_writes: nothing,
                },
            },
        },
    ],
    calls: {
        /// A port's attributes, stored whole through `port_attr`: the header's
        /// `ibv_query_port`. The context's own `query_port` where the table has it; otherwise
        /// the structure is zeroed and the exported function fills its leading part. 0, or
        /// the `errno` value.
        ///
        /// # Safety
        ///
        /// `context` is the open device the table was read for, and `port_attr` is valid for
        /// a write.
        port_attr: {
            signature: unsafe fn(
                context: *mut abi::ibv_context, port_num: u8, port_attr: *mut abi::ibv_port_attr,
            ) -> c_int,
            fails: { code: returned }, environmental: [EIO], on: context, moves_ownership: false,
            // a refused call runs no body, so not even the zeroing
            refused_writes: nothing,
            uses: { query_port: { required: false }, ibv_query_port: { required: true } },
            body: inline::port_attr, runs_library: false,
        },
    },
}
