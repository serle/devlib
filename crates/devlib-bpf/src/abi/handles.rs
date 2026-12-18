// SPDX-License-Identifier: BSD-2-Clause
// Transcribed from libbpf's `bpf/libbpf.h`:
// Copyright (C) 2013-2015 Alexei Starovoitov <ast@kernel.org>
// Copyright (C) 2015 Wang Nan <wangnan0@huawei.com>
// Copyright (C) 2015 Huawei Inc.

//! libbpf's handles, its two callbacks, and the two enumerations a signature names.

use core::ffi::{VaList, c_char, c_int, c_uint, c_void};

devlib::abi! {
    /// The printer: what libbpf calls for each line it would write to standard error.
    ///
    /// `format` and `args` are a `printf` format and its arguments; a printer that only counts
    /// or drops lines reads neither. It answers the number of bytes written, which libbpf
    /// ignores. It runs inside whichever call of the library has something to say, on that
    /// call's thread.
    pub type libbpf_print_fn_t = unsafe extern "C" fn(
        level: libbpf_print_level, format: *const c_char, args: VaList<'_>,
    ) -> c_int;

    /// Told of one record of a ring buffer.
    ///
    /// `data` is `size` bytes inside the ring, valid until the callback returns. It answers 0
    /// to go on, or a value below 0 to stop the poll, which then answers that value. It runs
    /// inside `ring_buffer__poll` and `ring_buffer__consume`, on the caller's thread.
    pub type ring_buffer_sample_fn =
        unsafe extern "C" fn(ctx: *mut c_void, data: *mut c_void, size: usize) -> c_int;

    /// A BPF object: the programs and maps of one ELF file, opened and then loaded.
    #[abi(c = "struct bpf_object", opaque)]
    pub struct bpf_object;

    /// One program of an object. The object frees it.
    #[abi(c = "struct bpf_program", opaque)]
    pub struct bpf_program;

    /// One map of an object. The object frees it.
    #[abi(c = "struct bpf_map", opaque)]
    pub struct bpf_map;

    /// An attachment of a program: detached and freed by `bpf_link__destroy`.
    #[abi(c = "struct bpf_link", opaque)]
    pub struct bpf_link;

    /// A reader of one or more ring-buffer maps.
    #[abi(c = "struct ring_buffer", opaque)]
    pub struct ring_buffer;

    /// A map's kind. A number of its own type, since the kernel adds kinds: the ones this
    /// crate's owners meet are named, any other is written by its number.
    #[abi(c = "enum bpf_map_type", prefix = "BPF_MAP_TYPE_")]
    #[repr(transparent)]
    pub struct bpf_map_type(pub c_uint);

    impl bpf_map_type {
        /// No kind: what a map that was never given one reads as.
        pub const UNSPEC: Self = Self(0);
        /// A hash table.
        pub const HASH: Self = Self(1);
        /// An array: every slot exists, and none can be deleted.
        pub const ARRAY: Self = Self(2);
        /// An array of `AF_XDP` sockets, which a program redirects frames to.
        pub const XSKMAP: Self = Self(17);
        /// A ring buffer a program writes records to and the process reads.
        pub const RINGBUF: Self = Self(27);
        /// An arena: pages a program and the process share at one address, allocated lazily.
        pub const ARENA: Self = Self(33);
    }

    /// How loud a line given to the printer is.
    #[abi(c = "enum libbpf_print_level", prefix = "LIBBPF_")]
    #[repr(transparent)]
    pub struct libbpf_print_level(pub c_uint);

    impl libbpf_print_level {
        /// Something went wrong, or was worked around: a load that lost its type information
        /// says so at this level only.
        pub const WARN: Self = Self(0);
        /// What the library did.
        pub const INFO: Self = Self(1);
        /// Every step.
        pub const DEBUG: Self = Self(2);
    }
}
