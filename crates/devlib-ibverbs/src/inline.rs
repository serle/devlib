// SPDX-License-Identifier: Linux-OpenIB
// Transcribed from rdma-core's `infiniband/verbs.h`:
// Copyright (c) 2004, 2005 Topspin Communications.  All rights reserved.
// Copyright (c) 2004, 2011-2012 Intel Corporation.  All rights reserved.
// Copyright (c) 2005, 2006, 2007 Cisco Systems, Inc.  All rights reserved.
// Copyright (c) 2005 PathScale, Inc.  All rights reserved.

//! What the header compiles into each C program beyond a call through one slot, written
//! again in Rust: `ibv_query_port`, which chooses between a slot and the exported function.
//!
//! The functions that are one call through a slot (`ibv_post_send`, `ibv_poll_cq` and the
//! rest) need no body: the slot is the entry.

use core::ffi::c_int;
use core::mem::size_of;

use devlib::{Binds, MayBind};
use worldports::World;

use crate::abi::{ibv_context, ibv_port_attr};
use crate::catalogue::{Inside, ibv_query_port, query_port};

/// The header's `ibv_query_port`: the context's own function with the structure's size, or,
/// where it has none, the structure zeroed and the exported function, which fills what old
/// binaries know.
///
/// # Safety
///
/// `context` is the open device the table was read for, and `port_attr` is valid for a write.
#[inline]
pub(crate) unsafe fn port_attr<W: World, T, const ALWAYS: bool>(
    table: Inside<'_, crate::catalogue::port_attr, W, T, ALWAYS>,
    context: *mut ibv_context,
    port_num: u8,
    port_attr: *mut ibv_port_attr,
) -> c_int
where
    T: MayBind<query_port> + Binds<ibv_query_port>,
{
    // SAFETY: the caller's contract, with the structure's whole size.
    let own = unsafe { table.query_port(context, port_num, port_attr, size_of::<ibv_port_attr>()) };
    if let Some(answer) = own {
        return answer;
    }
    // SAFETY: the caller gives room for the whole structure, and all zeros is one.
    unsafe { port_attr.write_bytes(0, 1) };
    // SAFETY: the caller's contract; the function writes the structure's leading part.
    unsafe { table.ibv_query_port(context, port_num, port_attr.cast()) }
}
