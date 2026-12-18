// SPDX-License-Identifier: BSD-3-Clause
// Transcribed from SPDK's `spdk/env.h`:
// Copyright (C) 2015 Intel Corporation.
// Copyright (c) NetApp, Inc.
// Copyright (c) 2023, NVIDIA CORPORATION & AFFILIATES.

//! The env layer: the options it starts with, and a PCI address.

use core::ffi::{c_char, c_int, c_void};
use core::mem::size_of;

/// The flag of memory a device may be given: every allocation a command uses has it
/// (`SPDK_MALLOC_DMA`). With no flag at all `spdk_zmalloc` answers null.
pub const SPDK_MALLOC_DMA: u32 = 0x01;

/// The flag of memory other processes of the same shared-memory group may map
/// (`SPDK_MALLOC_SHARE`).
pub const SPDK_MALLOC_SHARE: u32 = 0x02;

/// "Any NUMA node", for an allocation (`SPDK_ENV_NUMA_ID_ANY`).
pub const SPDK_ENV_NUMA_ID_ANY: c_int = -1;

/// What `spdk_vtophys` answers for memory it cannot translate (`SPDK_VTOPHYS_ERROR`).
pub const SPDK_VTOPHYS_ERROR: u64 = u64::MAX;

devlib::abi! {
    /// A PCI address: domain, bus, device, function.
    #[abi(c = "struct spdk_pci_addr")]
    #[repr(C)]
    pub struct spdk_pci_addr {
        /// The domain.
        pub domain: u32,
        /// The bus.
        pub bus: u8,
        /// The device.
        pub dev: u8,
        /// The function.
        pub func: u8,
    }

    /// What the env layer starts with. Begin from [`spdk_env_opts::sized`], give it to
    /// `spdk_env_opts_init`, then set what differs.
    ///
    /// Every pointer is read during `spdk_env_init` and not kept.
    #[abi(c = "struct spdk_env_opts")]
    #[repr(C)]
    pub struct spdk_env_opts {
        /// The process's name, a prefix of its files.
        pub name: *const c_char,
        /// The cores to run on, as a hexadecimal mask or a list in brackets.
        pub core_mask: *const c_char,
        /// Which CPU each lcore runs on.
        pub lcore_map: *const c_char,
        /// The shared-memory group; -1 for none.
        pub shm_id: c_int,
        /// The number of memory channels; -1 for the EAL's default.
        pub mem_channel: c_int,
        /// The main core; -1 for the first of the mask.
        pub main_core: c_int,
        /// The memory to reserve, in megabytes; -1 for the EAL's default.
        pub mem_size: c_int,
        /// Leaves the PCI bus alone: no device is scanned, and `spdk_vtophys` translates
        /// nothing.
        pub no_pci: bool,
        /// One memory segment per huge page.
        pub hugepage_single_segments: bool,
        /// Removes the huge-page files once they are mapped.
        pub unlink_hugepage: bool,
        /// Runs on ordinary pages: no device can be driven, and a fabrics transport can.
        pub no_huge: bool,
        /// Reserved.
        pub reserved: u32,
        /// How many addresses `pci_blocked` or `pci_allowed` holds.
        pub num_pci_addr: usize,
        /// Where huge pages are mounted; null for the system's.
        pub hugedir: *const c_char,
        /// Devices to leave alone.
        pub pci_blocked: *mut spdk_pci_addr,
        /// The only devices to touch.
        pub pci_allowed: *mut spdk_pci_addr,
        /// How addresses are given to devices: `"pa"` or `"va"`; null for the EAL's choice.
        pub iova_mode: *const c_char,
        /// Where the EAL maps its memory.
        pub base_virtaddr: u64,
        /// More arguments for the EAL, as one C string.
        pub env_context: *mut c_void,
        /// The token of a virtual function's parent.
        pub vf_token: *const c_char,
        /// How large the caller believes this structure is: what tells the library which
        /// fields exist.
        pub opts_size: usize,
        /// Fails an allocation that cannot come from the node asked for.
        pub enforce_numa: bool,
        /// Reserved.
        pub reserved2: [u8; 7],
    }
}

impl spdk_env_opts {
    /// Zeros, with `opts_size` this structure's size: what `spdk_env_opts_init` must be given.
    /// It keeps the size it finds and writes the whole structure whatever the size says, and
    /// `spdk_env_init` then reads no field past that size.
    #[must_use]
    pub fn sized() -> Self {
        Self {
            opts_size: size_of::<Self>(),
            ..Self::default()
        }
    }
}
