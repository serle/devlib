// SPDX-License-Identifier: Linux-OpenIB
// The types here are transcribed from rdma-core's `infiniband/verbs.h`:
// Copyright (c) 2004, 2005 Topspin Communications.  All rights reserved.
// Copyright (c) 2004, 2011-2012 Intel Corporation.  All rights reserved.
// Copyright (c) 2005, 2006, 2007 Cisco Systems, Inc.  All rights reserved.
// Copyright (c) 2005 PathScale, Inc.  All rights reserved.
// Copyright (c) 2020 Intel Corporation.  All rights reserved.

//! An open device as the library lays it out, with the functions it keeps there: the data
//! path of a C program is the header's inline functions, each a call through one of these.

use core::ffi::{c_int, c_uint, c_void};

use super::{
    ibv_advise_mr_advice, ibv_alloc_dm_attr, ibv_cq, ibv_device, ibv_device_attr_ex, ibv_dm,
    ibv_mr, ibv_mw, ibv_mw_type, ibv_pd, ibv_port_attr, ibv_qp, ibv_query_device_ex_input,
    ibv_recv_wr, ibv_send_wr, ibv_sge, ibv_srq, ibv_wc,
};

devlib::abi! {
    /// glibc's mutex, which the library's objects hold: only its size matters here.
    #[abi(c = "pthread_mutex_t")]
    #[repr(C)]
    pub struct pthread_mutex_t {
        /// The mutex's words, which only the library reads.
        #[abi(padding)]
        pub words: [u64; 5],
    }

    /// glibc's condition variable, which the library's objects hold: only its size matters
    /// here.
    #[abi(c = "pthread_cond_t")]
    #[repr(C)]
    pub struct pthread_cond_t {
        /// The condition's words, which only the library reads.
        #[abi(padding)]
        pub words: [u64; 6],
    }

    /// The functions a provider keeps in every open device.
    ///
    /// The header's data-path functions (`ibv_post_send`, `ibv_poll_cq` and the rest) are
    /// inline calls through these; the fields named `_compat_` are placeholders the library
    /// keeps for old binaries.
    #[abi(c = "struct ibv_context_ops")]
    #[repr(C)]
    pub struct ibv_context_ops {
        /// A placeholder.
        pub _compat_query_device: *mut c_void,
        /// A placeholder.
        pub _compat_query_port: *mut c_void,
        /// A placeholder.
        pub _compat_alloc_pd: *mut c_void,
        /// A placeholder.
        pub _compat_dealloc_pd: *mut c_void,
        /// A placeholder.
        pub _compat_reg_mr: *mut c_void,
        /// A placeholder.
        pub _compat_rereg_mr: *mut c_void,
        /// A placeholder.
        pub _compat_dereg_mr: *mut c_void,
        /// Allocates a memory window: what the header's `ibv_alloc_mw` calls.
        pub alloc_mw: Option<unsafe extern "C" fn(*mut ibv_pd, ibv_mw_type) -> *mut ibv_mw>,
        /// Binds a type 1 window by a call. Not called by this crate.
        pub bind_mw: *mut c_void,
        /// Frees a memory window: what the header's `ibv_dealloc_mw` calls.
        pub dealloc_mw: Option<unsafe extern "C" fn(*mut ibv_mw) -> c_int>,
        /// A placeholder.
        pub _compat_create_cq: *mut c_void,
        /// Polls a completion queue: what `ibv_poll_cq` calls.
        pub poll_cq: Option<unsafe extern "C" fn(*mut ibv_cq, c_int, *mut ibv_wc) -> c_int>,
        /// Asks for an event at the queue's next completion: what `ibv_req_notify_cq` calls.
        pub req_notify_cq: Option<unsafe extern "C" fn(*mut ibv_cq, c_int) -> c_int>,
        /// A placeholder.
        pub _compat_cq_event: *mut c_void,
        /// A placeholder.
        pub _compat_resize_cq: *mut c_void,
        /// A placeholder.
        pub _compat_destroy_cq: *mut c_void,
        /// A placeholder.
        pub _compat_create_srq: *mut c_void,
        /// A placeholder.
        pub _compat_modify_srq: *mut c_void,
        /// A placeholder.
        pub _compat_query_srq: *mut c_void,
        /// A placeholder.
        pub _compat_destroy_srq: *mut c_void,
        /// Posts receive requests to a shared receive queue: what `ibv_post_srq_recv` calls.
        pub post_srq_recv: Option<unsafe extern "C" fn(*mut ibv_srq, *mut ibv_recv_wr, *mut *mut ibv_recv_wr) -> c_int>,
        /// A placeholder.
        pub _compat_create_qp: *mut c_void,
        /// A placeholder.
        pub _compat_query_qp: *mut c_void,
        /// A placeholder.
        pub _compat_modify_qp: *mut c_void,
        /// A placeholder.
        pub _compat_destroy_qp: *mut c_void,
        /// Posts send requests to a queue pair: what `ibv_post_send` calls.
        pub post_send: Option<unsafe extern "C" fn(*mut ibv_qp, *mut ibv_send_wr, *mut *mut ibv_send_wr) -> c_int>,
        /// Posts receive requests to a queue pair: what `ibv_post_recv` calls.
        pub post_recv: Option<unsafe extern "C" fn(*mut ibv_qp, *mut ibv_recv_wr, *mut *mut ibv_recv_wr) -> c_int>,
        /// A placeholder.
        pub _compat_create_ah: *mut c_void,
        /// A placeholder.
        pub _compat_destroy_ah: *mut c_void,
        /// A placeholder.
        pub _compat_attach_mcast: *mut c_void,
        /// A placeholder.
        pub _compat_detach_mcast: *mut c_void,
        /// A placeholder.
        pub _compat_async_event: *mut c_void,
    }

    /// An open device: what every other call is made on.
    #[abi(c = "struct ibv_context")]
    #[repr(C)]
    pub struct ibv_context {
        /// The device that was opened.
        pub device: *mut ibv_device,
        /// The provider's data-path functions.
        pub ops: ibv_context_ops,
        /// The file the library's commands to the kernel go through.
        pub cmd_fd: c_int,
        /// The file asynchronous events are read from: readable when one waits.
        pub async_fd: c_int,
        /// How many completion vectors the device has.
        pub num_comp_vectors: c_int,
        /// The library's lock over the context.
        pub mutex: pthread_mutex_t,
        /// A marker: all ones where the context sits at the end of a [`verbs_context`].
        pub abi_compat: *mut c_void,
    }

    /// The attributes the exported `ibv_query_port` stores: the leading part of
    /// [`ibv_port_attr`], as binaries built before rdma-core 25 know it. The header declares
    /// the name only.
    #[abi(c = "struct _compat_ibv_port_attr", opaque)]
    pub struct _compat_ibv_port_attr;

    /// What every open device of a current provider sits at the end of: the functions added
    /// since the first ABI.
    ///
    /// The structure grows at its front, so a field's distance from the end is what holds
    /// across releases, and `sz` says how far back the library's own copy reaches. This is the
    /// structure as rdma-core 61 has it; a newer header has more fields before these.
    #[abi(c = "struct verbs_context")]
    #[repr(C)]
    pub struct verbs_context {
        /// The provider's `reg_mr_ex`. Not called by this crate.
        pub reg_mr_ex: *mut c_void,
        /// The provider's `dealloc_dmah`. Not called by this crate.
        pub dealloc_dmah: *mut c_void,
        /// The provider's `alloc_dmah`. Not called by this crate.
        pub alloc_dmah: *mut c_void,
        /// Asks a port's attributes, storing at most the given number of bytes: what the
        /// header's `ibv_query_port` calls.
        pub query_port:
            Option<unsafe extern "C" fn(*mut ibv_context, u8, *mut ibv_port_attr, usize) -> c_int>,
        /// Advises the device of a coming use of a region's range: what the header's
        /// `ibv_advise_mr` calls.
        pub advise_mr: Option<
            unsafe extern "C" fn(*mut ibv_pd, ibv_advise_mr_advice, u32, *mut ibv_sge, u32) -> c_int,
        >,
        /// The provider's `alloc_null_mr`. Not called by this crate.
        pub alloc_null_mr: *mut c_void,
        /// The provider's `read_counters`. Not called by this crate.
        pub read_counters: *mut c_void,
        /// The provider's `attach_counters_point_flow`. Not called by this crate.
        pub attach_counters_point_flow: *mut c_void,
        /// The provider's `create_counters`. Not called by this crate.
        pub create_counters: *mut c_void,
        /// The provider's `destroy_counters`. Not called by this crate.
        pub destroy_counters: *mut c_void,
        /// Registers a range of device memory, addressed from 0: what the header's
        /// `ibv_reg_dm_mr` calls.
        pub reg_dm_mr: Option<
            unsafe extern "C" fn(*mut ibv_pd, *mut ibv_dm, u64, usize, c_uint) -> *mut ibv_mr,
        >,
        /// Allocates device memory: what the header's `ibv_alloc_dm` calls.
        pub alloc_dm:
            Option<unsafe extern "C" fn(*mut ibv_context, *mut ibv_alloc_dm_attr) -> *mut ibv_dm>,
        /// Frees device memory: what the header's `ibv_free_dm` calls.
        pub free_dm: Option<unsafe extern "C" fn(*mut ibv_dm) -> c_int>,
        /// The provider's `modify_flow_action_esp`. Not called by this crate.
        pub modify_flow_action_esp: *mut c_void,
        /// The provider's `destroy_flow_action`. Not called by this crate.
        pub destroy_flow_action: *mut c_void,
        /// The provider's `create_flow_action_esp`. Not called by this crate.
        pub create_flow_action_esp: *mut c_void,
        /// The provider's `modify_qp_rate_limit`. Not called by this crate.
        pub modify_qp_rate_limit: *mut c_void,
        /// The provider's `alloc_parent_domain`. Not called by this crate.
        pub alloc_parent_domain: *mut c_void,
        /// The provider's `dealloc_td`. Not called by this crate.
        pub dealloc_td: *mut c_void,
        /// The provider's `alloc_td`. Not called by this crate.
        pub alloc_td: *mut c_void,
        /// The provider's `modify_cq`. Not called by this crate.
        pub modify_cq: *mut c_void,
        /// The provider's `post_srq_ops`. Not called by this crate.
        pub post_srq_ops: *mut c_void,
        /// The provider's `destroy_rwq_ind_table`. Not called by this crate.
        pub destroy_rwq_ind_table: *mut c_void,
        /// The provider's `create_rwq_ind_table`. Not called by this crate.
        pub create_rwq_ind_table: *mut c_void,
        /// The provider's `destroy_wq`. Not called by this crate.
        pub destroy_wq: *mut c_void,
        /// The provider's `modify_wq`. Not called by this crate.
        pub modify_wq: *mut c_void,
        /// The provider's `create_wq`. Not called by this crate.
        pub create_wq: *mut c_void,
        /// The provider's `query_rt_values`. Not called by this crate.
        pub query_rt_values: *mut c_void,
        /// The provider's `create_cq_ex`. Not called by this crate.
        pub create_cq_ex: *mut c_void,
        /// The library's own data (`priv` in C).
        #[abi(padding)]
        pub private: *mut c_void,
        /// Asks what the device can do, storing at most the given number of bytes: what the
        /// header's `ibv_query_device_ex` calls.
        pub query_device_ex: Option<
            unsafe extern "C" fn(
                *mut ibv_context,
                *const ibv_query_device_ex_input,
                *mut ibv_device_attr_ex,
                usize,
            ) -> c_int,
        >,
        /// The provider's `ibv_destroy_flow`. Not called by this crate.
        pub ibv_destroy_flow: *mut c_void,
        /// A placeholder.
        #[abi(padding)]
        pub abi_placeholder2: *mut c_void,
        /// The provider's `ibv_create_flow`. Not called by this crate.
        pub ibv_create_flow: *mut c_void,
        /// A placeholder.
        #[abi(padding)]
        pub abi_placeholder1: *mut c_void,
        /// The provider's `open_qp`. Not called by this crate.
        pub open_qp: *mut c_void,
        /// The provider's `create_qp_ex`. Not called by this crate.
        pub create_qp_ex: *mut c_void,
        /// The provider's `get_srq_num`. Not called by this crate.
        pub get_srq_num: *mut c_void,
        /// The provider's `create_srq_ex`. Not called by this crate.
        pub create_srq_ex: *mut c_void,
        /// The provider's `open_xrcd`. Not called by this crate.
        pub open_xrcd: *mut c_void,
        /// The provider's `close_xrcd`. Not called by this crate.
        pub close_xrcd: *mut c_void,
        /// A placeholder.
        #[abi(padding)]
        pub abi_placeholder3: u64,
        /// How many bytes of this structure the library's own copy has, counted back from its
        /// end.
        pub sz: usize,
        /// The open device itself: the last field, and what the program holds a pointer to.
        pub context: ibv_context,
    }
}
