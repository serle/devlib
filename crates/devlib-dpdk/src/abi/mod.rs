// SPDX-License-Identifier: BSD-3-Clause
// The types here are transcribed from DPDK's headers:
// Copyright(c) 2010-2018 Intel Corporation
// Copyright(c) 2010-2014 Intel Corporation.
// Copyright 2014 6WIND S.A.
// Copyright(c) 2016 6WIND S.A.
// Copyright 2019 6WIND S.A.
// Copyright 2016 Mellanox Technologies, Ltd
// Copyright(C) 2021 Marvell International Ltd.
// Copyright(c) 2022 SmartShare Systems

//! DPDK's C types, as the headers of 25.11 declare them: the ones the catalogue's signatures
//! name, and the ones the bursts and the allocation read.
//!
//! A type the program only passes on is opaque here. A run of C bit fields is one integer field
//! with a getter and a setter per C name. Every layout is compared with the installed headers
//! by the crate's `abi` test.
//!
//! Always write these qualified (`abi::rte_eth_fp_ops`): some entries of the catalogue have the
//! name of the type they hold.

#![expect(
    non_camel_case_types,
    reason = "each type keeps its C name, so the headers and the guides read across"
)]

mod conf;
mod fast;
mod flow;
mod mbuf;
mod port;

pub use conf::*;
pub use fast::{
    LCORE_ID_ANY, RTE_MEMPOOL_CACHE_MAX_SIZE, RTE_PKTMBUF_HEADROOM, eth_rx_burst_t, eth_tx_burst_t,
    rte_eth_fp_ops, rte_ethdev_qdata, rte_mempool, rte_mempool_cache, rte_mempool_dequeue_t,
    rte_mempool_mem_cb_t, rte_mempool_memhdr, rte_mempool_ops, rte_mempool_ops_table,
    rte_pktmbuf_extmem,
};
pub use flow::{
    rte_flow, rte_flow_action, rte_flow_action_type, rte_flow_attr, rte_flow_error,
    rte_flow_error_type, rte_flow_item, rte_flow_item_type,
};
pub use mbuf::{
    RTE_MBUF_F_EXTERNAL, RTE_MBUF_PORT_INVALID, rte_mbuf, rte_mbuf_dynfield, rte_mbuf_dynflag,
    rte_mbuf_ext_shared_info, rte_mbuf_extbuf_free_callback_t, rte_mbuf_hash, rte_mbuf_sched,
};
pub use port::*;

/// Every type here as C names it, with the layout Rust gives it, one list per group: what a
/// probe compiled against the installed headers is compared with.
pub const TYPES: [&[devlib::abi::Type]; 5] = [
    fast::TYPES,
    mbuf::TYPES,
    port::TYPES,
    conf::TYPES,
    flow::TYPES,
];

/// Every function type here, a callback, with what it takes and answers, one list per group:
/// what the crate's `prototypes` test compares with the headers' own types.
pub const CALLBACKS: [&[devlib::abi::Callback]; 5] = [
    fast::CALLBACKS,
    mbuf::CALLBACKS,
    port::CALLBACKS,
    conf::CALLBACKS,
    flow::CALLBACKS,
];

/// The headers that declare the types of [`TYPES`].
pub const HEADERS: &[&str] = &[
    "<time.h>",
    "<rte_eal.h>",
    "<rte_launch.h>",
    "<rte_epoll.h>",
    "<rte_dev.h>",
    "<rte_mempool.h>",
    "<rte_mbuf.h>",
    "<rte_mbuf_dyn.h>",
    "<rte_ethdev.h>",
    "<rte_flow.h>",
];

/// A build option of DPDK that a transcription here relies on, and what it must be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Assumed {
    /// The macro has this value.
    Is(i64),
    /// The macro is not defined.
    Unset,
    /// Defined or not: the transcription is right both ways.
    Either,
}

/// What the layouts and the three header functions written again in this crate assume of the
/// build of DPDK they run against. The crate's `abi` test asserts each against the installed
/// configuration.
pub const ASSUMES: &[(&str, Assumed)] = &[
    // the bursts
    ("RTE_ETHDEV_RXTX_CALLBACKS", Assumed::Either),
    ("RTE_ENABLE_TRACE_FP", Assumed::Unset),
    ("RTE_MBUF_HISTORY_DEBUG", Assumed::Unset),
    ("RTE_ETHDEV_DEBUG_RX", Assumed::Unset),
    ("RTE_ETHDEV_DEBUG_TX", Assumed::Unset),
    // the allocation
    ("RTE_MEMPOOL_CACHE_MAX_SIZE", Assumed::Is(512)),
    ("RTE_PKTMBUF_HEADROOM", Assumed::Is(128)),
    ("RTE_CACHE_LINE_SIZE", Assumed::Is(64)),
    ("RTE_LIBRTE_MEMPOOL_STATS", Assumed::Unset),
    ("RTE_LIBRTE_MEMPOOL_DEBUG", Assumed::Unset),
    ("RTE_LIBRTE_MBUF_DEBUG", Assumed::Unset),
    // `rte_mbuf` itself
    ("RTE_IOVA_IN_MBUF", Assumed::Is(1)),
];
