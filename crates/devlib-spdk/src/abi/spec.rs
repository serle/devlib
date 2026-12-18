// SPDX-License-Identifier: BSD-3-Clause
// Transcribed from SPDK's `spdk/nvme_spec.h`:
// Copyright (C) 2015 Intel Corporation. All rights reserved.
// Copyright (c) 2024 Samsung Electronics Co., Ltd. All rights reserved.

//! What the NVMe specification lays out: a command's completion and its status, the two
//! answers of the identify commands, and the numbers a controller's options take.

use core::ffi::c_uint;

use devlib::lease::Ended;

/// The flag of a write that must reach the medium before it completes
/// (`SPDK_NVME_IO_FLAGS_FORCE_UNIT_ACCESS`).
pub const SPDK_NVME_IO_FLAGS_FORCE_UNIT_ACCESS: u32 = 1 << 30;

/// The flag of a command the drive should not retry for long
/// (`SPDK_NVME_IO_FLAGS_LIMITED_RETRY`).
pub const SPDK_NVME_IO_FLAGS_LIMITED_RETRY: u32 = 1 << 31;

devlib::abi! {
    /// A queue's priority, where the controller arbitrates by weight.
    #[abi(c = "enum spdk_nvme_qprio", prefix = "SPDK_NVME_QPRIO_")]
    #[repr(transparent)]
    pub struct spdk_nvme_qprio(pub c_uint);

    impl spdk_nvme_qprio {
        /// Urgent.
        pub const URGENT: Self = Self(0);
        /// High.
        pub const HIGH: Self = Self(1);
        /// Medium.
        pub const MEDIUM: Self = Self(2);
        /// Low.
        pub const LOW: Self = Self(3);
    }

    /// How a controller arbitrates between its queues.
    #[abi(c = "enum spdk_nvme_cc_ams", prefix = "SPDK_NVME_CC_AMS_")]
    #[repr(transparent)]
    pub struct spdk_nvme_cc_ams(pub c_uint);

    impl spdk_nvme_cc_ams {
        /// Round robin, the default.
        pub const RR: Self = Self(0);
        /// Weighted round robin.
        pub const WRR: Self = Self(1);
        /// The vendor's own.
        pub const VS: Self = Self(7);
    }

    /// Which command sets a controller is asked to enable.
    #[abi(c = "enum spdk_nvme_cc_css", prefix = "SPDK_NVME_CC_CSS_")]
    #[repr(transparent)]
    pub struct spdk_nvme_cc_css(pub c_uint);

    impl spdk_nvme_cc_css {
        /// The NVM command set.
        pub const NVM: Self = Self(0);
        /// One or more I/O command sets.
        pub const IOCS: Self = Self(6);
        /// Admin commands only.
        pub const NOIO: Self = Self(7);
    }

    /// The kind of a status code: what [`spdk_nvme_status::sct`] answers.
    #[abi(c = "enum spdk_nvme_status_code_type", prefix = "SPDK_NVME_SCT_")]
    #[repr(transparent)]
    pub struct spdk_nvme_status_code_type(pub c_uint);

    impl spdk_nvme_status_code_type {
        /// A generic code, of [`spdk_nvme_generic_command_status_code`].
        pub const GENERIC: Self = Self(0);
        /// A code of the command that failed.
        pub const COMMAND_SPECIFIC: Self = Self(1);
        /// A media or data-integrity error.
        pub const MEDIA_ERROR: Self = Self(2);
        /// A path error.
        pub const PATH: Self = Self(3);
        /// The vendor's own.
        pub const VENDOR_SPECIFIC: Self = Self(7);
    }

    /// The generic status codes a caller of this crate meets: what [`spdk_nvme_status::sc`]
    /// answers under [`spdk_nvme_status_code_type::GENERIC`].
    #[abi(c = "enum spdk_nvme_generic_command_status_code", prefix = "SPDK_NVME_SC_")]
    #[repr(transparent)]
    pub struct spdk_nvme_generic_command_status_code(pub c_uint);

    impl spdk_nvme_generic_command_status_code {
        /// The command succeeded.
        pub const SUCCESS: Self = Self(0x00);
        /// A field of the command is not valid.
        pub const INVALID_FIELD: Self = Self(0x02);
        /// The data could not be transferred.
        pub const DATA_TRANSFER_ERROR: Self = Self(0x04);
        /// The controller failed inside.
        pub const INTERNAL_DEVICE_ERROR: Self = Self(0x06);
        /// The command was aborted because the program asked.
        pub const ABORTED_BY_REQUEST: Self = Self(0x07);
        /// The command was aborted because its queue was deleted: what a command still out
        /// is completed with when its pair is freed, reset or lost.
        pub const ABORTED_SQ_DELETION: Self = Self(0x08);
        /// The namespace, or its format, is not valid.
        pub const INVALID_NAMESPACE_OR_FORMAT: Self = Self(0x0b);
        /// The blocks named lie past the namespace's end.
        pub const LBA_OUT_OF_RANGE: Self = Self(0x80);
        /// The namespace has no room.
        pub const CAPACITY_EXCEEDED: Self = Self(0x81);
    }

    /// A completion's status, 16 bits: the phase tag, the code, the code's kind, the retry
    /// delay, "more" and "do not retry".
    #[abi(c = "struct spdk_nvme_status")]
    #[repr(C)]
    pub struct spdk_nvme_status {
        /// `p` (1 bit), `sc` (8), `sct` (3), `crd` (2), `m` (1) and `dnr` (1), from the lowest.
        #[abi(bits)]
        pub bits: u16,
    }

    /// How a command ended: what its callback is given, valid only during that call.
    #[abi(c = "struct spdk_nvme_cpl")]
    #[repr(C)]
    pub struct spdk_nvme_cpl {
        /// The command's own answer.
        pub cdw0: u32,
        /// More of it.
        pub cdw1: u32,
        /// Where the submission queue's head is.
        pub sqhd: u16,
        /// The submission queue.
        pub sqid: u16,
        /// The command's identifier.
        pub cid: u16,
        /// The status, as one number; [`spdk_nvme_cpl::status`] gives it its fields.
        #[abi(anonymous)]
        pub status_raw: u16,
    }

    /// A command as the controller reads it from a submission queue: 64 bytes, laid out by
    /// the NVMe specification.
    #[abi(c = "struct spdk_nvme_cmd")]
    #[repr(C)]
    pub struct spdk_nvme_cmd {
        /// The opcode (bits 0 to 7), the fused operation (8, 9) and how the data is pointed to
        /// (14, 15): C's bit fields `opc`, `fuse`, `rsvd1` and `psdt`.
        #[abi(bits)]
        pub opc_bits: u16,
        /// The command's identifier: the driver sets it.
        pub cid: u16,
        /// The namespace.
        pub nsid: u32,
        /// Reserved.
        pub rsvd2: u32,
        /// Reserved.
        pub rsvd3: u32,
        /// The metadata pointer.
        pub mptr: u64,
        /// The data pointer: two PRP entries, or one SGL descriptor.
        pub dptr: [u64; 2],
        /// Command-specific.
        #[abi(anonymous)]
        pub cdw10: u32,
        /// Command-specific.
        #[abi(anonymous)]
        pub cdw11: u32,
        /// Command-specific.
        #[abi(anonymous)]
        pub cdw12: u32,
        /// Command-specific.
        #[abi(anonymous)]
        pub cdw13: u32,
        /// Command-specific.
        pub cdw14: u32,
        /// Command-specific.
        pub cdw15: u32,
    }

    /// What a controller says of itself (the identify-controller answer), 4096 bytes laid
    /// out by the NVMe specification with no padding. The fields a caller reads are named;
    /// the bytes between are not.
    #[abi(c = "struct spdk_nvme_ctrlr_data")]
    #[repr(C, packed)]
    pub struct spdk_nvme_ctrlr_data {
        /// The PCI vendor.
        pub vid: u16,
        /// The PCI subsystem vendor.
        pub ssvid: u16,
        /// The serial number, in ASCII, padded with spaces.
        pub sn: [i8; 20],
        /// The model, in ASCII, padded with spaces.
        pub mn: [i8; 40],
        /// The firmware revision, in ASCII, padded with spaces.
        pub fr: [u8; 8],
        #[abi(padding)]
        rab_to_cmic: [u8; 5],
        /// The largest transfer, as a power of two of the smallest page; 0 for no limit.
        pub mdts: u8,
        /// The controller's number in its subsystem.
        pub cntlid: u16,
        /// The specification's version the controller follows.
        #[abi(anonymous)]
        pub ver: u32,
        #[abi(padding)]
        rtd3r_to_cqes: [u8; 430],
        /// The most commands a queue may hold.
        pub maxcmd: u16,
        /// How many namespaces the subsystem may have.
        pub nn: u32,
        #[abi(padding)]
        oncs_to_fna: [u8; 5],
        /// The volatile write cache: bit 0 says one is present.
        pub vwc: u8,
        #[abi(padding)]
        awun_to_reserved4: [u8; 242],
        /// The subsystem's NQN, a C string.
        pub subnqn: [u8; 256],
        #[abi(padding)]
        rest: [u8; 3072],
    }

    /// What a namespace says of itself (the identify-namespace answer), 4096 bytes. The
    /// fields a caller reads are named; the bytes between are not.
    #[abi(c = "struct spdk_nvme_ns_data")]
    #[repr(C)]
    pub struct spdk_nvme_ns_data {
        /// The namespace's size, in blocks.
        pub nsze: u64,
        /// Its capacity, in blocks.
        pub ncap: u64,
        /// How many blocks are in use.
        pub nuse: u64,
        /// Its features, as bits.
        pub nsfeat: u8,
        /// How many block formats it has, less one.
        pub nlbaf: u8,
        /// Which format is in use: see `format_index`.
        pub flbas: u8,
        #[abi(padding)]
        mc_to_reserved: [u8; 77],
        /// The namespace's 128-bit identifier.
        pub nguid: [u8; 16],
        /// Its 64-bit identifier.
        pub eui64: u64,
        /// The block formats: in each, bits 16 to 23 are the block size as a power of two.
        pub lbaf: [u32; 64],
        /// The vendor's own bytes.
        pub vendor_specific: [u8; 3712],
    }
}

impl spdk_nvme_status {
    /// The phase tag.
    #[must_use]
    pub const fn p(self) -> bool {
        self.bits & 1 != 0
    }

    /// The status code: 0 for success under the generic kind.
    #[must_use]
    pub const fn sc(self) -> u8 {
        ((self.bits >> 1) & 0xff) as u8
    }

    /// The kind of the status code.
    #[must_use]
    pub const fn sct(self) -> spdk_nvme_status_code_type {
        spdk_nvme_status_code_type(((self.bits >> 9) & 0x7) as c_uint)
    }

    /// The command retry delay.
    #[must_use]
    pub const fn crd(self) -> u8 {
        ((self.bits >> 12) & 0x3) as u8
    }

    /// Whether the controller has more to say in its error log.
    #[must_use]
    pub const fn m(self) -> bool {
        self.bits & (1 << 14) != 0
    }

    /// Whether sending the command again would fail the same way.
    #[must_use]
    pub const fn dnr(self) -> bool {
        self.bits & (1 << 15) != 0
    }

    /// Whether the command failed: its code or its code's kind is not 0. The header's
    /// `spdk_nvme_cpl_is_error`.
    #[must_use]
    pub const fn is_error(self) -> bool {
        self.sc() != 0 || self.sct().0 != 0
    }
}

impl spdk_nvme_cpl {
    /// The status, with its fields.
    #[must_use]
    pub const fn status(&self) -> spdk_nvme_status {
        spdk_nvme_status {
            bits: self.status_raw,
        }
    }

    /// Whose word the completion is.
    ///
    /// | Status | Origin |
    /// |---|---|
    /// | generic `ABORTED_SQ_DELETION` or `ABORTED_BY_REQUEST` | [`Ended::Synthesized`]: what SPDK completes a command still out with when its pair is freed, disconnected or failed, or its controller reset or removed (`nvme_qpair_manual_complete_request`, `nvme_pcie_qpair_manual_complete_tracker` in SPDK 26.01), with no word from the controller |
    /// | any other | [`Ended::Device`]: the controller wrote it |
    ///
    /// A controller writes the same two codes itself after a Delete SQ or an Abort command it
    /// acknowledged. SPDK issues those only as it frees a pair or resets the controller, and
    /// reports no acknowledgement a program can read, so the two codes are answered
    /// `Synthesized` whichever wrote them: the reading that never reuses memory the
    /// controller may still reach. No SPDK completion is [`Ended::Flushed`].
    #[must_use]
    pub const fn ended(&self) -> Ended {
        let status = self.status();
        let aborted = status.sc() as c_uint
            == spdk_nvme_generic_command_status_code::ABORTED_SQ_DELETION.0
            || status.sc() as c_uint == spdk_nvme_generic_command_status_code::ABORTED_BY_REQUEST.0;
        if status.sct().0 == spdk_nvme_status_code_type::GENERIC.0 && aborted {
            Ended::Synthesized
        } else {
            Ended::Device
        }
    }
}

impl spdk_nvme_ctrlr_data {
    /// Whether the controller has a volatile write cache, so that a flush does something.
    #[must_use]
    pub const fn vwc_present(&self) -> bool {
        self.vwc & 1 != 0
    }
}

impl spdk_nvme_ns_data {
    /// The index of the format in use, into `lbaf`: the low four bits of `flbas`, and, where
    /// `nlbaf` is above 16, its bits 5 and 6 above them (the header: "to be ignored if nlbaf
    /// <= 16").
    #[must_use]
    pub const fn format_index(&self) -> usize {
        let low = (self.flbas & 0xf) as usize;
        if self.nlbaf > 16 {
            low | (((self.flbas >> 5) & 0x3) as usize) << 4
        } else {
            low
        }
    }

    /// The size of a block in the format in use, in bytes; `None` where the format's
    /// exponent is no size of 32 bits. The data is the drive's, or the far end's: the
    /// specification allows 9 (512 bytes) and more, and nothing here trusts it to.
    #[must_use]
    pub const fn block_size(&self) -> Option<u32> {
        let format = self.lbaf[self.format_index()];
        1_u32.checked_shl((format >> 16) & 0xff)
    }
}

#[cfg(test)]
mod tests {
    use devlib::lease::Ended;

    use super::spdk_nvme_cpl;

    fn cpl(sct: u16, sc: u16) -> spdk_nvme_cpl {
        spdk_nvme_cpl {
            status_raw: (sct << 9) | (sc << 1),
            ..Default::default()
        }
    }

    #[test]
    fn spdks_two_aborts_are_synthesized_and_every_other_status_the_controllers() {
        assert_eq!(cpl(0, 0x08).ended(), Ended::Synthesized, "a deleted queue");
        assert_eq!(
            cpl(0, 0x07).ended(),
            Ended::Synthesized,
            "an abort asked for"
        );
        assert_eq!(cpl(0, 0x00).ended(), Ended::Device);
        assert_eq!(cpl(0, 0x80).ended(), Ended::Device, "out of range");
        assert_eq!(
            cpl(2, 0x08).ended(),
            Ended::Device,
            "a media code, not the generic abort"
        );
    }
}
