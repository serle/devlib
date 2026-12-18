// SPDX-License-Identifier: BSD-3-Clause
// The types here are transcribed from SPDK's headers:
// Copyright (C) 2015 Intel Corporation. All rights reserved.
// Copyright (c) NetApp, Inc.
// Copyright (c) 2019-2021 Mellanox Technologies LTD. All rights reserved.
// Copyright (c) 2021-2024 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// Copyright (c) 2023 Samsung Electronics Co., Ltd. All rights reserved.
// Copyright (c) 2024 Samsung Electronics Co., Ltd. All rights reserved.
// Copyright (C) 2016 Intel Corporation.
// Copyright (C) 2017 Intel Corporation.
// Copyright (C) 2021 Intel Corporation.  All rights reserved.
// Copyright (c) 2019 Mellanox Technologies LTD. All rights reserved.
// Copyright (c) 2021, 2023 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// Copyright (c) 2022, NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// Copyright (c) 2023 NVIDIA CORPORATION & AFFILIATES. All rights reserved.

//! SPDK's C types, as the headers of 26.01 declare them: the ones the catalogue's signatures
//! name, and the ones a caller reads behind a pointer the library answers.
//!
//! The env layer's and the NVMe driver's come first; the threads', the subsystems' and the
//! block-device layer's are for a program that goes through SPDK's bdevs.
//!
//! A type the program only passes on is opaque here. A run of C bit fields is one integer
//! field with a getter per C name. The two 4096-byte answers of the identify commands name
//! the fields a caller reads, each at its place, with unnamed bytes between. Every layout is
//! compared with the installed headers by the crate's `abi` test.
//!
//! Always write these qualified (`abi::spdk_nvme_ctrlr`).

#![expect(
    non_camel_case_types,
    reason = "each type keeps its C name, so the headers and the guides read across"
)]

mod bdev;
mod dma;
mod env;
mod nvme;
mod spec;
mod thread;

pub use bdev::{
    spdk_bdev, spdk_bdev_desc, spdk_bdev_event_cb_t, spdk_bdev_event_type, spdk_bdev_io,
    spdk_bdev_io_completion_cb, spdk_bdev_io_type, spdk_bdev_io_wait_cb, spdk_bdev_io_wait_entry,
};
pub use dma::{
    iovec, spdk_dma_device_type, spdk_memory_domain, spdk_memory_domain_ctx,
    spdk_memory_domain_rdma_ctx, spdk_memory_domain_translate_memory_cb,
    spdk_memory_domain_translation_ctx, spdk_memory_domain_translation_ctx_rdma,
    spdk_memory_domain_translation_result, spdk_memory_domain_translation_result_rdma,
    spdk_nvme_rdma_hooks,
};
pub use env::{
    SPDK_ENV_NUMA_ID_ANY, SPDK_MALLOC_DMA, SPDK_MALLOC_SHARE, SPDK_VTOPHYS_ERROR, spdk_env_opts,
    spdk_pci_addr,
};
pub use nvme::{
    spdk_nvme_attach_cb, spdk_nvme_cmd_cb, spdk_nvme_ctrlr, spdk_nvme_ctrlr_opts,
    spdk_nvme_detach_ctx, spdk_nvme_io_qpair_opts, spdk_nvme_io_qpair_opts_queue, spdk_nvme_ns,
    spdk_nvme_ns_cmd_ext_io_opts, spdk_nvme_ns_flags, spdk_nvme_probe_cb,
    spdk_nvme_qp_failure_reason, spdk_nvme_qpair, spdk_nvme_remove_cb, spdk_nvme_timeout_cb,
    spdk_nvme_transport_id, spdk_nvme_transport_type, spdk_nvmf_adrfam,
};
pub use spec::{
    SPDK_NVME_IO_FLAGS_FORCE_UNIT_ACCESS, SPDK_NVME_IO_FLAGS_LIMITED_RETRY, spdk_nvme_cc_ams,
    spdk_nvme_cc_css, spdk_nvme_cmd, spdk_nvme_cpl, spdk_nvme_ctrlr_data,
    spdk_nvme_generic_command_status_code, spdk_nvme_ns_data, spdk_nvme_qprio, spdk_nvme_status,
    spdk_nvme_status_code_type,
};

pub use thread::{
    SPDK_RPC_RUNTIME, SPDK_RPC_STARTUP, spdk_cpuset, spdk_io_channel, spdk_msg_fn,
    spdk_new_thread_fn, spdk_subsystem_fini_fn, spdk_subsystem_init_fn, spdk_thread,
};

/// Every type here as C names it, with the layout Rust gives it, one list per group: what a
/// probe compiled against the installed headers is compared with.
pub const TYPES: [&[devlib::abi::Type]; 6] = [
    env::TYPES,
    nvme::TYPES,
    spec::TYPES,
    thread::TYPES,
    bdev::TYPES,
    dma::TYPES,
];

/// Every function type here, a callback, with what it takes and answers, one list per group:
/// what the crate's `prototypes` test compares with the headers' own types.
pub const CALLBACKS: [&[devlib::abi::Callback]; 6] = [
    env::CALLBACKS,
    nvme::CALLBACKS,
    spec::CALLBACKS,
    thread::CALLBACKS,
    bdev::CALLBACKS,
    dma::CALLBACKS,
];

/// The headers that declare the types of [`TYPES`].
pub const HEADERS: &[&str] = &[
    "<spdk/env.h>",
    "<spdk/env_dpdk.h>",
    "<spdk/nvme.h>",
    "<spdk/cpuset.h>",
    "<spdk/thread.h>",
    "<spdk/init.h>",
    "<spdk/rpc.h>",
    "<spdk/bdev.h>",
    "<spdk/dma.h>",
];

/// The constants the headers define as macros, each with the value this crate gives it: the
/// crate's `abi` test prints each from the installed headers.
pub const MACROS: &[(&str, u64)] = &[
    ("SPDK_MALLOC_DMA", SPDK_MALLOC_DMA as u64),
    ("SPDK_MALLOC_SHARE", SPDK_MALLOC_SHARE as u64),
    ("SPDK_VTOPHYS_ERROR", SPDK_VTOPHYS_ERROR),
    ("SPDK_RPC_STARTUP", SPDK_RPC_STARTUP as u64),
    ("SPDK_RPC_RUNTIME", SPDK_RPC_RUNTIME as u64),
    (
        "SPDK_NVME_IO_FLAGS_FORCE_UNIT_ACCESS",
        SPDK_NVME_IO_FLAGS_FORCE_UNIT_ACCESS as u64,
    ),
    (
        "SPDK_NVME_IO_FLAGS_LIMITED_RETRY",
        SPDK_NVME_IO_FLAGS_LIMITED_RETRY as u64,
    ),
];
