//! The failure codes of libbpf's entries: the host's error numbers, and libbpf's own fourteen,
//! from 4000 up, each under its C name less the `LIBBPF_ERRNO__` prefix.
//!
//! An entry answers either kind the same way: negated, or in `errno` beside a null pointer.

use core::num::NonZeroI32;

pub use devlib::errno::*;

/// Writes libbpf's own codes once: the constants, and [`ALL`].
macro_rules! own {
    ($($name:ident = $number:literal, $doc:literal;)*) => {
        $(
            #[doc = $doc]
            pub const $name: NonZeroI32 = NonZeroI32::new($number).unwrap();
        )*

        /// libbpf's own codes with their names, in number order. (The host's error numbers
        /// are [`devlib::errno::ALL`].)
        pub const ALL: &[(&str, NonZeroI32)] = &[$((stringify!($name), $name)),*];
    };
}

own! {
    LIBELF = 4000, "The ELF library failed on the object.";
    FORMAT = 4001, "The bytes are no BPF object, or one cut short.";
    KVERSION = 4002, "No longer answered: a wrong or missing `version` section.";
    ENDIAN = 4003, "The object is of the other byte order.";
    INTERNAL = 4004, "A fault inside libbpf.";
    RELOC = 4005, "A relocation of the object failed.";
    LOAD = 4006, "No longer answered: a program load failed for no known reason.";
    VERIFY = 4007, "No longer answered: the verifier refused; libbpf 1.x answers `EACCES`.";
    PROG2BIG = 4008, "No longer answered: the program is too large.";
    KVER = 4009, "No longer answered: a wrong kernel version.";
    PROGTYPE = 4010, "No longer answered: the kernel lacks the program's kind.";
    WRNGPID = 4011, "A netlink answer came for another process.";
    INVSEQ = 4012, "A netlink answer came out of sequence.";
    NLPARSE = 4013, "A netlink answer could not be parsed.";
}
