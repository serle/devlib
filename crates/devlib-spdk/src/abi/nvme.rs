// SPDX-License-Identifier: BSD-3-Clause
// Transcribed from SPDK's `spdk/nvme.h` and `spdk/nvmf_spec.h`:
// Copyright (C) 2015 Intel Corporation. All rights reserved.
// Copyright (c) 2019-2021 Mellanox Technologies LTD. All rights reserved.
// Copyright (c) 2021-2024 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// Copyright (c) 2023 Samsung Electronics Co., Ltd. All rights reserved.

//! The NVMe driver: a controller, its namespaces and queue pairs, where a controller is and
//! how it is reached, the options of a controller and of a pair, and the functions the driver
//! calls back.

use core::ffi::{c_char, c_int, c_uint, c_void};

use super::dma::spdk_memory_domain;
use super::spec::{spdk_nvme_cc_ams, spdk_nvme_cc_css, spdk_nvme_cpl, spdk_nvme_qprio};

devlib::abi! {
    /// Runs when a command ends, inside a poll of its queue pair or as the pair is freed: `ctx`
    /// is the word the command was submitted with, and `cpl` is valid only during the call.
    pub type spdk_nvme_cmd_cb = unsafe extern "C" fn(ctx: *mut c_void, cpl: *const spdk_nvme_cpl);

    /// Asked of each controller a probe finds: whether to attach it. It may change `opts`.
    pub type spdk_nvme_probe_cb = unsafe extern "C" fn(
        cb_ctx: *mut c_void,
        trid: *const spdk_nvme_transport_id,
        opts: *mut spdk_nvme_ctrlr_opts,
    ) -> bool;

    /// Told of each controller a probe attached. The controller is the program's from then on.
    pub type spdk_nvme_attach_cb = unsafe extern "C" fn(
        cb_ctx: *mut c_void,
        trid: *const spdk_nvme_transport_id,
        ctrlr: *mut spdk_nvme_ctrlr,
        opts: *const spdk_nvme_ctrlr_opts,
    );

    /// Told of a controller that was removed from the machine.
    pub type spdk_nvme_remove_cb =
        unsafe extern "C" fn(cb_ctx: *mut c_void, ctrlr: *mut spdk_nvme_ctrlr);

    /// Told of a command that has been out longer than the controller's timeout: `qpair` is null
    /// for an admin command. The command is still out, and its own callback has not run.
    pub type spdk_nvme_timeout_cb = unsafe extern "C" fn(
        cb_arg: *mut c_void,
        ctrlr: *mut spdk_nvme_ctrlr,
        qpair: *mut spdk_nvme_qpair,
        cid: u16,
    );

    /// An attached controller.
    #[abi(c = "struct spdk_nvme_ctrlr", opaque)]
    pub struct spdk_nvme_ctrlr;

    /// A namespace of a controller.
    #[abi(c = "struct spdk_nvme_ns", opaque)]
    pub struct spdk_nvme_ns;

    /// A queue pair: where commands are submitted and their completions are found.
    #[abi(c = "struct spdk_nvme_qpair", opaque)]
    pub struct spdk_nvme_qpair;

    /// Detaches in progress.
    #[abi(c = "struct spdk_nvme_detach_ctx", opaque)]
    pub struct spdk_nvme_detach_ctx;

    /// How a controller is reached.
    #[abi(c = "enum spdk_nvme_transport_type", prefix = "SPDK_NVME_TRANSPORT_")]
    #[repr(transparent)]
    pub struct spdk_nvme_transport_type(pub c_uint);

    impl spdk_nvme_transport_type {
        /// A drive on this machine's PCI bus.
        pub const PCIE: Self = Self(256);
        /// Over RDMA.
        pub const RDMA: Self = Self(1);
        /// Over Fibre Channel.
        pub const FC: Self = Self(2);
        /// Over TCP.
        pub const TCP: Self = Self(3);
        /// Through vfio-user.
        pub const VFIOUSER: Self = Self(1024);
        /// A transport the program registered; also what an unknown name parses as.
        pub const CUSTOM: Self = Self(4096);
        /// A fabrics transport the program registered.
        pub const CUSTOM_FABRICS: Self = Self(4097);
    }

    /// The family of a fabrics address.
    #[abi(c = "enum spdk_nvmf_adrfam", prefix = "SPDK_NVMF_ADRFAM_")]
    #[repr(transparent)]
    pub struct spdk_nvmf_adrfam(pub c_uint);

    impl spdk_nvmf_adrfam {
        /// IPv4.
        pub const IPV4: Self = Self(1);
        /// IPv6.
        pub const IPV6: Self = Self(2);
        /// InfiniBand.
        pub const IB: Self = Self(3);
        /// Fibre Channel.
        pub const FC: Self = Self(4);
        /// Inside one host.
        pub const INTRA_HOST: Self = Self(0xfe);
    }

    /// Why a queue pair failed. A program reads it for its log, and decides nothing by it:
    /// which value a dead far end leaves depends on the transport.
    #[abi(c = "enum spdk_nvme_qp_failure_reason", prefix = "SPDK_NVME_QPAIR_FAILURE_")]
    #[repr(transparent)]
    pub struct spdk_nvme_qp_failure_reason(pub c_uint);

    impl spdk_nvme_qp_failure_reason {
        /// It has not failed, or nothing recorded why.
        pub const NONE: Self = Self(0);
        /// This side ended it: a reset does.
        pub const LOCAL: Self = Self(1);
        /// The far end ended it.
        pub const REMOTE: Self = Self(2);
        /// Not known.
        pub const UNKNOWN: Self = Self(3);
        /// The controller is being reset.
        pub const RESET: Self = Self(4);
    }

    /// What a namespace supports: what `spdk_nvme_ns_get_flags` answers, as bits.
    #[abi(c = "enum spdk_nvme_ns_flags", flags, prefix = "SPDK_NVME_NS_")]
    #[repr(transparent)]
    pub struct spdk_nvme_ns_flags(pub c_uint);

    impl spdk_nvme_ns_flags {
        /// The deallocate command.
        pub const DEALLOCATE_SUPPORTED: Self = Self(1);
        /// The flush command.
        pub const FLUSH_SUPPORTED: Self = Self(1 << 1);
        /// Reservations.
        pub const RESERVATION_SUPPORTED: Self = Self(1 << 2);
        /// The write-zeroes command.
        pub const WRITE_ZEROES_SUPPORTED: Self = Self(1 << 3);
        /// End-to-end data protection.
        pub const DPS_PI_SUPPORTED: Self = Self(1 << 4);
        /// Metadata carried inside each block.
        pub const EXTENDED_LBA_SUPPORTED: Self = Self(1 << 5);
        /// The write-uncorrectable command.
        pub const WRITE_UNCORRECTABLE_SUPPORTED: Self = Self(1 << 6);
        /// The compare command.
        pub const COMPARE_SUPPORTED: Self = Self(1 << 7);
    }

    /// Where a controller is: the transport, and its address there. All zeros, the default,
    /// is what `spdk_nvme_transport_id_parse` must start from, since it writes only the
    /// fields whose keys it meets.
    #[abi(c = "struct spdk_nvme_transport_id")]
    #[repr(C)]
    pub struct spdk_nvme_transport_id {
        /// The transport's name, a C string.
        pub trstring: [c_char; 33],
        /// The transport.
        pub trtype: spdk_nvme_transport_type,
        /// The address's family, over fabrics.
        pub adrfam: spdk_nvmf_adrfam,
        /// The address, a C string: a PCI address, or an IP address.
        pub traddr: [c_char; 257],
        /// The service, a C string: over RDMA and TCP, the port.
        pub trsvcid: [c_char; 33],
        /// The subsystem's NQN, a C string.
        pub subnqn: [c_char; 224],
        /// The connection's priority, over TCP.
        pub priority: c_int,
    }

    /// A controller's options. Filled by `spdk_nvme_ctrlr_get_default_ctrlr_opts`, which
    /// stores the size it is given in `opts_size`; a caller then sets what differs.
    #[abi(c = "struct spdk_nvme_ctrlr_opts")]
    #[repr(C)]
    pub struct spdk_nvme_ctrlr_opts {
        /// How many I/O queues to ask the controller for.
        pub num_io_queues: u32,
        /// Puts submission queues in the controller's memory buffer.
        pub use_cmb_sqs: bool,
        /// Detaches without telling the controller to shut down.
        pub no_shn_notification: bool,
        /// Uses interrupts, not polls.
        pub enable_interrupts: bool,
        /// Reserved.
        pub reserved7: u8,
        /// How the controller arbitrates between queues.
        pub arb_mechanism: spdk_nvme_cc_ams,
        /// How many commands one queue may start in a round, as a power of two.
        pub arbitration_burst: u8,
        /// The weight of low-priority queues.
        pub low_priority_weight: u8,
        /// The weight of medium-priority queues.
        pub medium_priority_weight: u8,
        /// The weight of high-priority queues.
        pub high_priority_weight: u8,
        /// How long the far end waits for a keep-alive, in milliseconds; the admin poll
        /// sends one every half of it. 0 turns keep-alives off.
        pub keep_alive_timeout_ms: u32,
        /// How often the transport resends before the connection fails.
        pub transport_retry_count: u8,
        /// Reserved.
        pub reserved21: [u8; 3],
        /// The size of each I/O queue, in entries.
        pub io_queue_size: u32,
        /// This host's NQN, a C string.
        pub hostnqn: [c_char; 224],
        /// How many requests each I/O queue pair may hold, on the wire or waiting.
        pub io_queue_requests: u32,
        /// The local address to connect from, a C string; empty for the kernel's choice.
        pub src_addr: [c_char; 257],
        /// The local service to connect from, a C string.
        pub src_svcid: [c_char; 33],
        /// This host's 64-bit identifier.
        pub host_id: [u8; 8],
        /// This host's 128-bit identifier.
        pub extended_host_id: [u8; 16],
        /// Reserved.
        pub reserved570: [u8; 2],
        /// Which command sets to enable.
        pub command_set: spdk_nvme_cc_css,
        /// How long an admin command of the start-up may take, in milliseconds.
        pub admin_timeout_ms: u32,
        /// Checks each header's digest, over TCP.
        pub header_digest: bool,
        /// Checks each payload's digest, over TCP.
        pub data_digest: bool,
        /// Logs no failed command.
        pub disable_error_logging: bool,
        /// Over RDMA, how long the card waits for an acknowledgement, as an exponent; 0 for
        /// the card's default.
        pub transport_ack_timeout: u8,
        /// The size of the admin queue, in entries.
        pub admin_queue_size: u16,
        /// Reserved.
        pub reserved586: [u8; 6],
        /// How large the caller believes this structure is.
        pub opts_size: usize,
        /// How long to wait for the fabrics connect command's answer, in microseconds, once
        /// the transport is connected. It does not bound the transport's own wait.
        pub fabrics_connect_timeout_us: u64,
        /// Does not read the asymmetric-access log page.
        pub disable_read_ana_log_page: bool,
        /// Reserved.
        pub reserved610: [u8; 7],
        /// Does not read the changed-namespace log page on its event.
        pub disable_read_changed_ns_list_log_page: u8,
        /// Reserved.
        pub reserved617: [u8; 200],
        /// The type-of-service byte of the transport's packets.
        pub transport_tos: u8,
        /// The key for TLS, over TCP.
        pub tls_psk: *mut c_void,
        /// The key this host authenticates with.
        pub dhchap_key: *mut c_void,
        /// The key the controller authenticates with.
        pub dhchap_ctrlr_key: *mut c_void,
        /// The digests allowed in authentication, as bits.
        pub dhchap_digests: u32,
        /// The Diffie-Hellman groups allowed in authentication, as bits.
        pub dhchap_dhgroups: u32,
    }

    /// One queue of a pair in memory the caller provides, for a drive: all zeros lets the
    /// driver allocate it.
    #[abi(c = "__typeof__(((struct spdk_nvme_io_qpair_opts *)0)->sq)")]
    #[repr(C)]
    pub struct spdk_nvme_io_qpair_opts_queue {
        /// The queue's memory.
        pub vaddr: *mut c_void,
        /// Its physical address.
        pub paddr: u64,
        /// Its size, in bytes.
        pub buffer_size: u64,
    }

    /// A queue pair's options. Filled by `spdk_nvme_ctrlr_get_default_io_qpair_opts`, which
    /// stores the size it is given in `opts_size`.
    #[abi(c = "struct spdk_nvme_io_qpair_opts")]
    #[repr(C)]
    pub struct spdk_nvme_io_qpair_opts {
        /// The pair's priority.
        pub qprio: spdk_nvme_qprio,
        /// The size of the queue, in entries.
        pub io_queue_size: u32,
        /// How many requests the pair may hold, on the wire or waiting: one more submit
        /// answers `-ENOMEM`.
        pub io_queue_requests: u32,
        /// Holds submitted commands back until the next poll, which sends them together.
        #[abi(anonymous)]
        pub delay_cmd_submit: bool,
        /// Reserved.
        pub reserved13: [u8; 3],
        /// The submission queue's memory, for a drive.
        pub sq: spdk_nvme_io_qpair_opts_queue,
        /// The completion queue's memory, for a drive.
        pub cq: spdk_nvme_io_qpair_opts_queue,
        /// Makes the pair and does not connect it.
        pub create_only: bool,
        /// Connects without waiting; polls finish the connection.
        pub async_mode: bool,
        /// Does not merge neighbouring buffers of one command, on a drive.
        pub disable_pcie_sgl_merge: bool,
        /// Reserved.
        pub reserved67: [u8; 5],
        /// How large the caller believes this structure is.
        pub opts_size: usize,
    }

    /// What an extended read or write is given beside its buffer.
    ///
    /// A memory domain that describes the buffer (null for host memory the env layer knows),
    /// its context, the command's flags, and fields this crate leaves zero.
    #[abi(c = "struct spdk_nvme_ns_cmd_ext_io_opts")]
    #[repr(C)]
    pub struct spdk_nvme_ns_cmd_ext_io_opts {
        /// How large the caller believes this structure is.
        pub size: usize,
        /// The domain of the buffer: the transport asks it for each range's translation.
        pub memory_domain: *mut spdk_memory_domain,
        /// The context the domain's translation is given.
        pub memory_domain_ctx: *mut c_void,
        /// The command's flags, as the plain read's `io_flags`.
        pub io_flags: u32,
        /// Reserved.
        pub reserved28: [u8; 4],
        /// The metadata buffer, or null.
        pub metadata: *mut c_void,
        /// The application tag mask, for end-to-end protection.
        pub apptag_mask: u16,
        /// The application tag, for end-to-end protection.
        pub apptag: u16,
        /// Command dword 13.
        pub cdw13: u32,
        /// An accel sequence, or null.
        pub accel_sequence: *mut c_void,
    }
}

impl spdk_nvme_ns_cmd_ext_io_opts {
    /// Zeros, with `size` this structure's size: no domain, no flags.
    #[must_use]
    pub fn sized() -> Self {
        Self {
            size: size_of::<Self>(),
            ..Self::default()
        }
    }
}
