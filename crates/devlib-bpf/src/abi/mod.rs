// SPDX-License-Identifier: BSD-2-Clause
// The types here are transcribed from libbpf's `bpf/libbpf.h`:
// Copyright (C) 2013-2015 Alexei Starovoitov <ast@kernel.org>
// Copyright (C) 2015 Wang Nan <wangnan0@huawei.com>
// Copyright (C) 2015 Huawei Inc.

//! libbpf's C types, as the headers of 1.6 declare them.
//!
//! They are the handles the catalogue's signatures name, the option structures a caller fills,
//! and the numbers of the kernel's headers that a call of this crate is given or answers. A
//! handle is opaque: the program only passes it on. Every layout and every number is compared
//! with the installed headers by the crate's `abi` test.
//!
//! Always write these qualified (`abi::bpf_map`).

#![expect(
    non_camel_case_types,
    reason = "each type keeps its C name, so the headers and the guides read across"
)]

mod handles;
mod opts;

pub use handles::{
    bpf_link, bpf_map, bpf_map_type, bpf_object, bpf_program, libbpf_print_fn_t,
    libbpf_print_level, ring_buffer, ring_buffer_sample_fn,
};
pub use opts::{bpf_object_open_opts, bpf_xdp_query_opts, ring_buffer_opts};

/// A map write that makes the entry or replaces it (`BPF_ANY`).
pub const BPF_ANY: u64 = 0;
/// A map write that only makes the entry: `EEXIST` where it exists (`BPF_NOEXIST`).
pub const BPF_NOEXIST: u64 = 1;
/// A map write that only replaces the entry: `ENOENT` where it does not exist (`BPF_EXIST`).
pub const BPF_EXIST: u64 = 2;

/// The driver runs the program, on its own receive buffer (`XDP_ATTACHED_DRV`): native mode.
pub const XDP_ATTACHED_DRV: u8 = 1;
/// The stack runs the program, after the frame was copied into its own structure
/// (`XDP_ATTACHED_SKB`): generic mode.
pub const XDP_ATTACHED_SKB: u8 = 2;

/// The driver runs programs and obeys pass, drop, abort and transmit (`NETDEV_XDP_ACT_BASIC`).
pub const NETDEV_XDP_ACT_BASIC: u64 = 1;
/// The driver obeys a redirect (`NETDEV_XDP_ACT_REDIRECT`).
pub const NETDEV_XDP_ACT_REDIRECT: u64 = 2;
/// The driver can send a frame another device redirected to it (`NETDEV_XDP_ACT_NDO_XMIT`).
pub const NETDEV_XDP_ACT_NDO_XMIT: u64 = 4;
/// The driver offers zero-copy `AF_XDP` (`NETDEV_XDP_ACT_XSK_ZEROCOPY`).
pub const NETDEV_XDP_ACT_XSK_ZEROCOPY: u64 = 8;
/// The card itself can run a program (`NETDEV_XDP_ACT_HW_OFFLOAD`).
pub const NETDEV_XDP_ACT_HW_OFFLOAD: u64 = 16;
/// The driver receives frames of several buffers (`NETDEV_XDP_ACT_RX_SG`).
pub const NETDEV_XDP_ACT_RX_SG: u64 = 32;
/// The driver sends redirected frames of several buffers (`NETDEV_XDP_ACT_NDO_XMIT_SG`).
pub const NETDEV_XDP_ACT_NDO_XMIT_SG: u64 = 64;

/// Every type here as C names it, with the layout Rust gives it, one list per group: what a
/// probe compiled against the installed headers is compared with.
pub const TYPES: [&[devlib::abi::Type]; 2] = [handles::TYPES, opts::TYPES];

/// Every function type here, a callback, with what it takes and answers, one list per group:
/// what the crate's `prototypes` test compares with the headers' own types.
pub const CALLBACKS: [&[devlib::abi::Callback]; 2] = [handles::CALLBACKS, opts::CALLBACKS];

/// The headers that declare the types of [`TYPES`] and the numbers of [`MACROS`].
pub const HEADERS: &[&str] = &[
    "<stdarg.h>",
    "<bpf/libbpf.h>",
    "<bpf/bpf.h>",
    "<linux/bpf.h>",
    "<linux/if_link.h>",
    "<linux/netdev.h>",
];

/// The numbers the kernel's headers name, each with the value this crate gives it: the
/// crate's `abi` test prints each from the installed headers.
pub const MACROS: &[(&str, u64)] = &[
    ("BPF_ANY", BPF_ANY),
    ("BPF_NOEXIST", BPF_NOEXIST),
    ("BPF_EXIST", BPF_EXIST),
    ("XDP_ATTACHED_DRV", XDP_ATTACHED_DRV as u64),
    ("XDP_ATTACHED_SKB", XDP_ATTACHED_SKB as u64),
    ("NETDEV_XDP_ACT_BASIC", NETDEV_XDP_ACT_BASIC),
    ("NETDEV_XDP_ACT_REDIRECT", NETDEV_XDP_ACT_REDIRECT),
    ("NETDEV_XDP_ACT_NDO_XMIT", NETDEV_XDP_ACT_NDO_XMIT),
    ("NETDEV_XDP_ACT_XSK_ZEROCOPY", NETDEV_XDP_ACT_XSK_ZEROCOPY),
    ("NETDEV_XDP_ACT_HW_OFFLOAD", NETDEV_XDP_ACT_HW_OFFLOAD),
    ("NETDEV_XDP_ACT_RX_SG", NETDEV_XDP_ACT_RX_SG),
    ("NETDEV_XDP_ACT_NDO_XMIT_SG", NETDEV_XDP_ACT_NDO_XMIT_SG),
];
