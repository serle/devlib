// SPDX-License-Identifier: BSD-3-Clause
// Transcribed from SPDK's `spdk/bdev.h`:
// Copyright (C) 2016 Intel Corporation. All rights reserved.
// Copyright (c) 2019 Mellanox Technologies LTD. All rights reserved.
// Copyright (c) 2021, 2023 NVIDIA CORPORATION & AFFILIATES. All rights reserved.

//! The block-device layer: a bdev, an open descriptor of one, and a request in flight.

use core::ffi::{c_uint, c_void};

devlib::abi! {
    /// Told of what happens to an open bdev, on the thread that opened it. After
    /// [`spdk_bdev_event_type::REMOVE`] the program closes the descriptor, which lets the bdev
    /// go.
    pub type spdk_bdev_event_cb_t = unsafe extern "C" fn(
        r#type: spdk_bdev_event_type,
        bdev: *mut spdk_bdev,
        event_ctx: *mut c_void,
    );

    /// Runs when a request ends, inside a poll of the thread that submitted it: whether it
    /// succeeded, and the word it was submitted with. `bdev_io` is the callback's to free,
    /// with `spdk_bdev_free_io`, once.
    pub type spdk_bdev_io_completion_cb =
        unsafe extern "C" fn(bdev_io: *mut spdk_bdev_io, success: bool, cb_arg: *mut c_void);

    /// Runs when a request can be made again after `-ENOMEM`, with the word of its entry:
    /// inside the `spdk_bdev_free_io` that frees one on the waiting thread.
    pub type spdk_bdev_io_wait_cb = unsafe extern "C" fn(cb_arg: *mut c_void);

    /// A block device: a drive's namespace, a file, a run of memory, or a device built on
    /// others.
    #[abi(c = "struct spdk_bdev", opaque)]
    pub struct spdk_bdev;

    /// An open bdev: what `spdk_bdev_open_ext` answers and `spdk_bdev_close` ends.
    #[abi(c = "struct spdk_bdev_desc", opaque)]
    pub struct spdk_bdev_desc;

    /// One request in flight. Its completion callback is given it, and frees it.
    #[abi(c = "struct spdk_bdev_io", opaque)]
    pub struct spdk_bdev_io;

    /// What an event callback is told happened.
    #[abi(c = "enum spdk_bdev_event_type", prefix = "SPDK_BDEV_EVENT_")]
    #[repr(transparent)]
    pub struct spdk_bdev_event_type(pub c_uint);

    impl spdk_bdev_event_type {
        /// The bdev is going: close the descriptor.
        pub const REMOVE: Self = Self(0);
        /// Its size changed.
        pub const RESIZE: Self = Self(1);
        /// A zoned device has media events to read.
        pub const MEDIA_MANAGEMENT: Self = Self(2);
    }

    /// A kind of request, for asking a bdev whether it supports it.
    #[abi(c = "enum spdk_bdev_io_type", prefix = "SPDK_BDEV_IO_TYPE_")]
    #[repr(transparent)]
    pub struct spdk_bdev_io_type(pub c_uint);

    impl spdk_bdev_io_type {
        /// No request.
        pub const INVALID: Self = Self(0);
        /// A read.
        pub const READ: Self = Self(1);
        /// A write.
        pub const WRITE: Self = Self(2);
        /// Blocks given up.
        pub const UNMAP: Self = Self(3);
        /// A flush of the volatile cache.
        pub const FLUSH: Self = Self(4);
        /// A reset of the device.
        pub const RESET: Self = Self(5);
        /// An NVMe admin command passed through.
        pub const NVME_ADMIN: Self = Self(6);
        /// An NVMe I/O command passed through.
        pub const NVME_IO: Self = Self(7);
        /// The same, with metadata.
        pub const NVME_IO_MD: Self = Self(8);
        /// Blocks written as zeros.
        pub const WRITE_ZEROES: Self = Self(9);
        /// A zero-copy start or end.
        pub const ZCOPY: Self = Self(10);
        /// A zoned device's zone report.
        pub const GET_ZONE_INFO: Self = Self(11);
        /// A zone opened, closed, finished or reset.
        pub const ZONE_MANAGEMENT: Self = Self(12);
        /// An append to a zone.
        pub const ZONE_APPEND: Self = Self(13);
        /// A compare.
        pub const COMPARE: Self = Self(14);
        /// A compare, then a write if equal.
        pub const COMPARE_AND_WRITE: Self = Self(15);
        /// An abort of another request.
        pub const ABORT: Self = Self(16);
        /// A seek to the next hole.
        pub const SEEK_HOLE: Self = Self(17);
        /// A seek to the next data.
        pub const SEEK_DATA: Self = Self(18);
        /// A copy inside the device.
        pub const COPY: Self = Self(19);
        /// An NVMe I/O command passed through, with a vector and metadata.
        pub const NVME_IOV_MD: Self = Self(20);
        /// An NVMe subsystem reset.
        pub const NVME_NSSR: Self = Self(21);
        /// Blocks marked unreadable.
        pub const WRITE_UNCORRECTABLE: Self = Self(22);
    }

    /// What `spdk_bdev_queue_io_wait` is given: who to call when a request can be made again.
    /// The program fills the first three fields, and the entry stays where it is, untouched,
    /// until its callback runs.
    #[abi(c = "struct spdk_bdev_io_wait_entry")]
    #[repr(C)]
    pub struct spdk_bdev_io_wait_entry {
        /// The bdev waited on: the one given to `spdk_bdev_queue_io_wait`.
        pub bdev: *mut spdk_bdev,
        /// What runs when a request is free. Null is "not set": the library calls it unchecked.
        pub cb_fn: Option<spdk_bdev_io_wait_cb>,
        /// The word it is given.
        pub cb_arg: *mut c_void,
        /// Whether other requests wait on this one, which puts it at the head of the queue.
        pub dep_unblock: bool,
        #[abi(padding)]
        pad: [u8; 7],
        /// The library's link, two pointers, which it writes while the entry waits.
        pub link: [*mut c_void; 2],
    }
}
