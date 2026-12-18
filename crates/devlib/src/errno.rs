//! The error numbers of a Linux host, each a `NonZeroI32`: what a catalogue's `environmental:`
//! list names where its library reports failures as `errno` values.
//!
//! The numbers are those of the generic Linux table (`asm-generic/errno.h`), which x86-64,
//! 64-bit Arm and RISC-V share.

use core::num::NonZeroI32;

#[cfg(not(any(
    target_arch = "x86_64",
    target_arch = "aarch64",
    target_arch = "riscv64"
)))]
compile_error!(
    "devlib::errno holds the generic Linux error numbers: x86-64, 64-bit Arm and RISC-V"
);

macro_rules! errnos {
    ($($name:ident = $number:literal),* $(,)?) => {
        $(
            #[doc = concat!("`", stringify!($name), "`, ", stringify!($number), ".")]
            pub const $name: NonZeroI32 = NonZeroI32::new($number).unwrap();
        )*

        /// Every number here with its name, in number order.
        pub const ALL: &[(&str, NonZeroI32)] = &[$((stringify!($name), $name)),*];
    };
}

errnos! {
    EPERM = 1,
    ENOENT = 2,
    ESRCH = 3,
    EINTR = 4,
    EIO = 5,
    ENXIO = 6,
    E2BIG = 7,
    ENOEXEC = 8,
    EBADF = 9,
    ECHILD = 10,
    EAGAIN = 11,
    ENOMEM = 12,
    EACCES = 13,
    EFAULT = 14,
    EBUSY = 16,
    EEXIST = 17,
    EXDEV = 18,
    ENODEV = 19,
    ENOTDIR = 20,
    EISDIR = 21,
    EINVAL = 22,
    ENFILE = 23,
    EMFILE = 24,
    ENOTTY = 25,
    EFBIG = 27,
    ENOSPC = 28,
    ESPIPE = 29,
    EROFS = 30,
    EPIPE = 32,
    EDOM = 33,
    ERANGE = 34,
    EDEADLK = 35,
    ENAMETOOLONG = 36,
    ENOSYS = 38,
    ENOTEMPTY = 39,
    ENODATA = 61,
    ETIME = 62,
    EPROTO = 71,
    EOVERFLOW = 75,
    EMSGSIZE = 90,
    EPROTONOSUPPORT = 93,
    EOPNOTSUPP = 95,
    EAFNOSUPPORT = 97,
    EADDRINUSE = 98,
    EADDRNOTAVAIL = 99,
    ENETDOWN = 100,
    ENETUNREACH = 101,
    ECONNABORTED = 103,
    ECONNRESET = 104,
    ENOBUFS = 105,
    EISCONN = 106,
    ENOTCONN = 107,
    ETIMEDOUT = 110,
    ECONNREFUSED = 111,
    EHOSTUNREACH = 113,
    EALREADY = 114,
    EINPROGRESS = 115,
    ESTALE = 116,
    ECANCELED = 125,
}

#[cfg(test)]
mod tests {
    use super::ALL;

    #[test]
    fn the_numbers_rise_and_no_name_repeats() {
        assert!(ALL.windows(2).all(|w| w[0].1 < w[1].1 && w[0].0 != w[1].0));
        let of = |name| ALL.iter().find(|e| e.0 == name).map(|e| e.1.get());
        assert_eq!(
            (of("ENOMEM"), of("EINVAL"), of("EOPNOTSUPP")),
            (Some(12), Some(22), Some(95))
        );
    }
}
