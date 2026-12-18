// SPDX-License-Identifier: BSD-3-Clause
// Transcribed from SPDK's `spdk/dma.h` and `spdk/nvme.h`:
// Copyright (c) 2021-2022 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// Copyright (C) 2015 Intel Corporation. All rights reserved.

//! Memory domains, by which SPDK names memory a device other than the CPU reaches, and the
//! hooks by which the NVMe driver's RDMA transport takes a protection domain and keys from the
//! program instead of making its own.

use core::ffi::c_void;

use super::spdk_nvme_transport_id;

devlib::abi! {
    /// A memory domain: memory as one kind of device addresses it, with the functions that
    /// move data in and out of it. The library keeps one for host memory (the system domain).
    #[abi(c = "struct spdk_memory_domain", opaque)]
    pub struct spdk_memory_domain;

    /// The kind of device that reaches a memory domain's memory.
    #[abi(c = "enum spdk_dma_device_type", prefix = "SPDK_DMA_DEVICE_")]
    #[repr(transparent)]
    pub struct spdk_dma_device_type(pub core::ffi::c_uint);

    impl spdk_dma_device_type {
        /// An RDMA device: memory named by a protection domain, a remote key and an address.
        pub const TYPE_RDMA: Self = Self(0);
        /// A DMA device: memory named by physical or I/O virtual addresses.
        pub const TYPE_DMA: Self = Self(1);
        /// Memory the accel framework is transforming.
        pub const TYPE_ACCEL: Self = Self(2);
        /// The first of the range a vendor's own kinds are numbered in.
        pub const VENDOR_SPECIFIC_TYPE_START: Self = Self(1000);
        /// The last of that range.
        pub const VENDOR_SPECIFIC_TYPE_END: Self = Self(1999);
    }

    /// What a memory domain is made with, copied by `spdk_memory_domain_create`: the caller's
    /// context for it, which the kind of device says how to read.
    #[abi(c = "struct spdk_memory_domain_ctx")]
    #[repr(C)]
    pub struct spdk_memory_domain_ctx {
        /// The structure's size in bytes.
        pub size: usize,
        /// The context: for an RDMA domain, an [`spdk_memory_domain_rdma_ctx`].
        pub user_ctx: *mut c_void,
        /// The context's size in bytes.
        pub user_ctx_size: usize,
    }

    /// An RDMA domain's context: the protection domain its memory is registered in.
    #[abi(c = "struct spdk_memory_domain_rdma_ctx")]
    #[repr(C)]
    pub struct spdk_memory_domain_rdma_ctx {
        /// The structure's size in bytes.
        pub size: usize,
        /// The `struct ibv_pd *`.
        pub ibv_pd: *mut c_void,
    }

    /// The RDMA transport's hooks, copied by `spdk_nvme_rdma_init_hooks`.
    ///
    /// Where they are set, the transport asks the program for a controller's protection
    /// domain and for the key of each buffer, in place of allocating a domain and registering
    /// memory itself.
    #[abi(c = "struct spdk_nvme_rdma_hooks")]
    #[repr(C)]
    pub struct spdk_nvme_rdma_hooks {
        /// The protection domain for a controller at `trid` on the device `verbs` (a
        /// `struct ibv_context *`): a `struct ibv_pd *`, or null to have the transport make one.
        pub get_ibv_pd: Option<
            unsafe extern "C" fn(trid: *const spdk_nvme_transport_id, verbs: *mut c_void) -> *mut c_void,
        >,
        /// The remote key of `size` bytes at `buf`, registered in `pd`, which is what
        /// `get_ibv_pd` answered: 0 where the program has none.
        pub get_rkey: Option<unsafe extern "C" fn(pd: *mut c_void, buf: *mut c_void, size: usize) -> u64>,
        /// Gives back a key `get_rkey` answered, once its buffer is no longer the transport's.
        /// SPDK 26.01 declares it and never calls it.
        pub put_rkey: Option<unsafe extern "C" fn(key: u64)>,
    }
    /// One range of memory: where it starts and how many bytes (`struct iovec`).
    #[abi(c = "struct iovec")]
    #[repr(C)]
    pub struct iovec {
        /// Where it starts.
        pub iov_base: *mut c_void,
        /// How many bytes.
        pub iov_len: usize,
    }

    /// What a translation answers for an RDMA destination: the keys the range is registered
    /// under. In C a union with no name, of this one structure.
    #[abi(c = "__typeof__(((struct spdk_memory_domain_translation_result *)0)->rdma)")]
    #[repr(C)]
    pub struct spdk_memory_domain_translation_result_rdma {
        /// The local key.
        pub lkey: u32,
        /// The remote key.
        pub rkey: u32,
    }

    /// A translation's answer: the range as the destination domain addresses it, and for an
    /// RDMA destination its keys.
    #[abi(c = "struct spdk_memory_domain_translation_result")]
    #[repr(C)]
    pub struct spdk_memory_domain_translation_result {
        /// The structure's size in bytes, set by the caller.
        pub size: usize,
        /// How many ranges: 1 uses `iov`, more use `iovs`.
        pub iov_count: u32,
        /// The one range.
        pub iov: iovec,
        /// The ranges, where there are more than one: the translator's, kept until the I/O ends.
        pub iovs: *mut iovec,
        /// The destination domain the translation was asked for.
        pub dst_domain: *mut spdk_memory_domain,
        /// For an RDMA destination, the keys.
        pub rdma: spdk_memory_domain_translation_result_rdma,
    }

    /// What a translation is given about an RDMA destination: the queue pair. In C a union with
    /// no name, of this one structure.
    #[abi(c = "__typeof__(((struct spdk_memory_domain_translation_ctx *)0)->rdma)")]
    #[repr(C)]
    pub struct spdk_memory_domain_translation_ctx_rdma {
        /// The `struct ibv_qp *`.
        pub ibv_qp: *mut c_void,
    }

    /// What a translation is given about its destination.
    #[abi(c = "struct spdk_memory_domain_translation_ctx")]
    #[repr(C)]
    pub struct spdk_memory_domain_translation_ctx {
        /// The structure's size in bytes.
        pub size: usize,
        /// For an RDMA destination, the queue pair.
        pub rdma: spdk_memory_domain_translation_ctx_rdma,
    }

    /// A domain's translation: `addr` and `len` in `src_domain`'s space, as `dst_domain`
    /// addresses them, written to `result`. 0, or a negated errno.
    pub type spdk_memory_domain_translate_memory_cb = unsafe extern "C" fn(
        src_domain: *mut spdk_memory_domain,
        src_domain_ctx: *mut c_void,
        dst_domain: *mut spdk_memory_domain,
        dst_domain_ctx: *mut spdk_memory_domain_translation_ctx,
        addr: *mut c_void,
        len: usize,
        result: *mut spdk_memory_domain_translation_result,
    ) -> core::ffi::c_int;
}
