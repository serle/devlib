// SPDX-License-Identifier: Linux-OpenIB
// The types here are transcribed from rdma-core's `infiniband/verbs.h`:
// Copyright (c) 2004, 2005 Topspin Communications.  All rights reserved.
// Copyright (c) 2004, 2011-2012 Intel Corporation.  All rights reserved.
// Copyright (c) 2005, 2006, 2007 Cisco Systems, Inc.  All rights reserved.
// Copyright (c) 2005 PathScale, Inc.  All rights reserved.
// Copyright (c) 2020 Intel Corporation.  All rights reserved.

//! What is created on an open device: completion channels and queues, queue pairs, shared
//! receive queues and address handles. The library fills each in; a program reads the fields
//! it needs.

use core::ffi::{c_int, c_void};

use super::{ibv_context, ibv_pd, ibv_qp_state, ibv_qp_type, pthread_cond_t, pthread_mutex_t};

devlib::abi! {
    /// A completion channel: a file that becomes readable when a completion queue attached to
    /// it has an event.
    #[abi(c = "struct ibv_comp_channel")]
    #[repr(C)]
    pub struct ibv_comp_channel {
        /// The device the channel is on.
        pub context: *mut ibv_context,
        /// The file: readable when an event waits.
        pub fd: c_int,
        /// How many completion queues are attached.
        pub refcnt: c_int,
    }

    /// A completion queue.
    #[abi(c = "struct ibv_cq")]
    #[repr(C)]
    pub struct ibv_cq {
        /// The device the queue is on.
        pub context: *mut ibv_context,
        /// The channel its events arrive on, or null.
        pub channel: *mut ibv_comp_channel,
        /// The word given at creation, handed back with each event.
        pub cq_context: *mut c_void,
        /// The kernel's handle.
        pub handle: u32,
        /// How many entries the queue holds: at least what was asked for.
        pub cqe: c_int,
        /// The library's lock over the event counts.
        pub mutex: pthread_mutex_t,
        /// What a destroy waits on until every event is acknowledged.
        pub cond: pthread_cond_t,
        /// How many completion events were acknowledged.
        pub comp_events_completed: u32,
        /// How many asynchronous events were acknowledged.
        pub async_events_completed: u32,
    }

    /// A shared receive queue: receive requests several queue pairs take from.
    #[abi(c = "struct ibv_srq")]
    #[repr(C)]
    pub struct ibv_srq {
        /// The device the queue is on.
        pub context: *mut ibv_context,
        /// The word given at creation.
        pub srq_context: *mut c_void,
        /// The domain it was created in.
        pub pd: *mut ibv_pd,
        /// The kernel's handle.
        pub handle: u32,
        /// The library's lock over the event count.
        pub mutex: pthread_mutex_t,
        /// What a destroy waits on until every event is acknowledged.
        pub cond: pthread_cond_t,
        /// How many asynchronous events were acknowledged.
        pub events_completed: u32,
    }

    /// A queue pair: a send queue and a receive queue, one end of a connection.
    #[abi(c = "struct ibv_qp")]
    #[repr(C)]
    pub struct ibv_qp {
        /// The device the pair is on.
        pub context: *mut ibv_context,
        /// The word given at creation.
        pub qp_context: *mut c_void,
        /// The domain it was created in.
        pub pd: *mut ibv_pd,
        /// Where its send completions arrive.
        pub send_cq: *mut ibv_cq,
        /// Where its receive completions arrive.
        pub recv_cq: *mut ibv_cq,
        /// The shared receive queue it takes from, or null.
        pub srq: *mut ibv_srq,
        /// The kernel's handle.
        pub handle: u32,
        /// The number the peer names the pair by.
        pub qp_num: u32,
        /// The state the library last moved it to.
        pub state: ibv_qp_state,
        /// Its transport.
        pub qp_type: ibv_qp_type,
        /// The library's lock over the event count.
        pub mutex: pthread_mutex_t,
        /// What a destroy waits on until every event is acknowledged.
        pub cond: pthread_cond_t,
        /// How many asynchronous events were acknowledged.
        pub events_completed: u32,
    }

    /// An address handle: a path to a peer, which a datagram send names.
    #[abi(c = "struct ibv_ah")]
    #[repr(C)]
    pub struct ibv_ah {
        /// The device the handle is on.
        pub context: *mut ibv_context,
        /// The domain it was created in.
        pub pd: *mut ibv_pd,
        /// The kernel's handle.
        pub handle: u32,
    }
}
