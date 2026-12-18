// SPDX-License-Identifier: BSD-2-Clause
// Transcribed from libbpf's `bpf/libbpf.h`:
// Copyright (C) 2013-2015 Alexei Starovoitov <ast@kernel.org>
// Copyright (C) 2015 Wang Nan <wangnan0@huawei.com>
// Copyright (C) 2015 Huawei Inc.

//! The option structures. Each starts with `sz`, the size the caller filled: a newer libbpf
//! reads what lies past it as zero, and an older one refuses bytes past what it knows that
//! are not zero. So each is made with `sized()`, and laid out as libbpf 1.6 has it.
//!
//! Every byte of a structure is a field here, the compiler's padding too: libbpf reads the
//! bytes between the last field it knows and `sz`, and refuses the call where one is not
//! zero, so no byte may be left to chance. (A query whose options had four bytes of padding
//! at the end was refused with `EINVAL` on its second call, with whatever the stack held.)

use core::ffi::c_char;
use core::mem::size_of;

devlib::abi! {
    /// What `bpf_object__open_mem` is told beyond the bytes.
    #[abi(c = "struct bpf_object_open_opts")]
    #[repr(C)]
    pub struct bpf_object_open_opts {
        /// How much of this structure the caller filled.
        pub sz: usize,
        /// The object's name; null for one made of the buffer's address. Cut to 15 bytes.
        pub object_name: *const c_char,
        /// Accepts map definitions with members the library does not know.
        pub relaxed_maps: bool,
        #[abi(padding)]
        after_relaxed_maps: [u8; 7],
        /// Where maps that ask to be pinned are pinned; null for `/sys/fs/bpf`.
        pub pin_root_path: *const c_char,
        #[abi(padding)]
        removed: [u8; 8],
        /// Kernel configuration text that overrides the system's, for `CONFIG_` externs.
        pub kconfig: *const c_char,
        /// A file of type information to relocate against, in place of the kernel's.
        pub btf_custom_path: *const c_char,
        /// Where the kernel writes its log of a type-information or program load: the
        /// verifier's reasons, when it refuses. Each load overwrites the last.
        pub kernel_log_buf: *mut c_char,
        /// The size of `kernel_log_buf`. A log that does not fit fails the load with `ENOSPC`.
        pub kernel_log_size: usize,
        /// 0: the kernel is asked for a log only once a load has failed. Above 0: from the
        /// first attempt, also for a load that succeeds.
        pub kernel_log_level: u32,
        #[abi(padding)]
        after_log_level: [u8; 4],
        /// The BPF file system to derive a token from; null for the library's default.
        pub bpf_token_path: *const c_char,
    }

    /// What `bpf_xdp_query` answers about an interface. Every field but `sz` is an output.
    #[abi(c = "struct bpf_xdp_query_opts")]
    #[repr(C)]
    pub struct bpf_xdp_query_opts {
        /// How much of this structure the caller offers.
        pub sz: usize,
        /// The id of the one program attached, where there is one mode in use; else 0.
        pub prog_id: u32,
        /// The id of the program the driver runs; 0 for none.
        pub drv_prog_id: u32,
        /// The id of the program the card itself runs; 0 for none.
        pub hw_prog_id: u32,
        /// The id of the program the stack runs (generic mode); 0 for none.
        pub skb_prog_id: u32,
        /// Which mode is in use: 0 none, [`XDP_ATTACHED_DRV`](super::XDP_ATTACHED_DRV),
        /// [`XDP_ATTACHED_SKB`](super::XDP_ATTACHED_SKB), 3 the card, 4 several.
        pub attach_mode: u8,
        #[abi(padding)]
        after_attach_mode: [u8; 7],
        /// What the driver can do: the `NETDEV_XDP_ACT_` bits.
        pub feature_flags: u64,
        /// The most chunks a zero-copy frame may span; 0 where the driver has no zero-copy.
        pub xdp_zc_max_segs: u32,
        #[abi(padding)]
        end: [u8; 4],
    }

    /// What `ring_buffer__new` is told: nothing yet.
    #[abi(c = "struct ring_buffer_opts")]
    #[repr(C)]
    pub struct ring_buffer_opts {
        /// How much of this structure the caller filled.
        pub sz: usize,
    }
}

impl bpf_object_open_opts {
    /// Zeros, with `sz` this structure's size.
    #[must_use]
    pub fn sized() -> Self {
        Self {
            sz: size_of::<Self>(),
            ..Self::default()
        }
    }
}

impl bpf_xdp_query_opts {
    /// Zeros, with `sz` this structure's size.
    #[must_use]
    pub fn sized() -> Self {
        Self {
            sz: size_of::<Self>(),
            ..Self::default()
        }
    }
}

impl ring_buffer_opts {
    /// Zeros, with `sz` this structure's size.
    #[must_use]
    pub fn sized() -> Self {
        Self {
            sz: size_of::<Self>(),
        }
    }
}

#[cfg(test)]
mod tests {
    use core::mem::{offset_of, size_of};

    use super::{bpf_object_open_opts, bpf_xdp_query_opts, ring_buffer_opts};

    /// Each field starts where the one before it ends, and the last ends the structure: no
    /// byte is the compiler's padding, so `sized()` leaves none unset.
    #[test]
    fn no_byte_of_an_option_structure_is_left_to_the_compiler() {
        macro_rules! packed {
            ($ty:ty { $($field:ident: $size:expr),* $(,)? }) => {{
                let mut at = 0;
                $(
                    assert_eq!(offset_of!($ty, $field), at, stringify!($field));
                    at += $size;
                )*
                assert_eq!(at, size_of::<$ty>(), stringify!($ty));
            }};
        }
        packed!(bpf_object_open_opts {
            sz: 8,
            object_name: 8,
            relaxed_maps: 1,
            after_relaxed_maps: 7,
            pin_root_path: 8,
            removed: 8,
            kconfig: 8,
            btf_custom_path: 8,
            kernel_log_buf: 8,
            kernel_log_size: 8,
            kernel_log_level: 4,
            after_log_level: 4,
            bpf_token_path: 8,
        });
        packed!(bpf_xdp_query_opts {
            sz: 8,
            prog_id: 4,
            drv_prog_id: 4,
            hw_prog_id: 4,
            skb_prog_id: 4,
            attach_mode: 1,
            after_attach_mode: 7,
            feature_flags: 8,
            xdp_zc_max_segs: 4,
            end: 4,
        });
        packed!(ring_buffer_opts { sz: 8 });
        assert_eq!(bpf_xdp_query_opts::sized().end, [0; 4]);
    }
}
