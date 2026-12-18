// SPDX-License-Identifier: BSD-3-Clause
// Transcribed from SPDK's `spdk/thread.h`, `spdk/cpuset.h`, `spdk/init.h` and `spdk/rpc.h`:
// Copyright (C) 2016 Intel Corporation.
// Copyright (C) 2017 Intel Corporation.
// Copyright (C) 2021 Intel Corporation.  All rights reserved.
// Copyright (c) 2022, NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// Copyright (c) 2023 NVIDIA CORPORATION & AFFILIATES. All rights reserved.

//! SPDK's threads, which a program polls, and the subsystems that start on one.

use core::ffi::{c_char, c_int, c_void};

/// The state in which the methods of a configuration that set SPDK up are allowed
/// (`SPDK_RPC_STARTUP`): what the library begins in.
pub const SPDK_RPC_STARTUP: u32 = 0x1;

/// The state in which every other method is allowed, the making of a bdev among them
/// (`SPDK_RPC_RUNTIME`). A method the current state does not allow is skipped, with no error.
pub const SPDK_RPC_RUNTIME: u32 = 0x2;

devlib::abi! {
    /// Told of each thread SPDK creates, for a program that schedules them itself; it answers
    /// 0, or a value below 0 to refuse the thread.
    pub type spdk_new_thread_fn = unsafe extern "C" fn(thread: *mut spdk_thread) -> c_int;

    /// A message: run once, by a later poll of the thread it was sent to, on whichever OS
    /// thread polls.
    pub type spdk_msg_fn = unsafe extern "C" fn(ctx: *mut c_void);

    /// Told that the subsystems have started, or a configuration has loaded: `rc` is 0, or a
    /// negated errno.
    ///
    /// It runs inside a poll of the thread that asked, or inside the call that asked where
    /// nothing had to wait.
    pub type spdk_subsystem_init_fn = unsafe extern "C" fn(rc: c_int, ctx: *mut c_void);

    /// Told that the subsystems have stopped: inside a poll of the thread that asked, or
    /// inside the call that asked where nothing had to wait.
    pub type spdk_subsystem_fini_fn = unsafe extern "C" fn(ctx: *mut c_void);

    /// One of SPDK's threads: a queue of messages and pollers that runs when an OS thread
    /// calls `spdk_thread_poll` on it. It is no OS thread.
    #[abi(c = "struct spdk_thread", opaque)]
    pub struct spdk_thread;

    /// A thread's way to an I/O device: the bdev layer's per-thread state for one descriptor.
    #[abi(c = "struct spdk_io_channel", opaque)]
    pub struct spdk_io_channel;

    /// A set of CPUs, up to 1024: the cores an `spdk_thread` would rather run on. A program
    /// that polls its threads itself passes null for "any".
    #[abi(c = "struct spdk_cpuset")]
    #[repr(C)]
    pub struct spdk_cpuset {
        /// Room for the set as text, which the library's formatter writes.
        pub str: [c_char; 257],
        /// One bit per CPU, the lowest bit of the first byte CPU 0.
        pub cpus: [u8; 128],
    }
}
