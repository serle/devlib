//! Physical-address mode. A program without the privilege to read physical addresses
//! (`CAP_SYS_ADMIN`) is refused the EAL in it. One with it (`tests/pa_mode_root.sh` runs this
//! test binary as root, and nothing else) starts the EAL in PA mode and checks both owners:
//!
//! - devlib-dpdk's `External::register` refuses the program's memory `EOPNOTSUPP` before any
//!   DPDK call: physical addresses are the pinning layer's to tell, not DPDK's to record.
//! - devlib-spdk's `Registration::new` over that EAL requires huge pages, which it reads from
//!   the kernel (`PROCMAP_QUERY`) before any call: SPDK records one physical address per 2 MiB (the
//!   first 4 KiB page's) and trusts the rest to follow, so plain 4 KiB pages are refused typed
//!   (`RegisterError::NotHugePage`), every time; a range of a 1 GiB huge page is accepted, at a
//!   device address that is its physical one.
//!
//! Behind `test_hw`: the same port and drive as `double_map.rs`, on `vfio-pci`, which
//! `tests/double_map.sh` (unprivileged) or `tests/pa_mode_root.sh` (privileged) binds and gives
//! back. Without them it says so and passes.

#![cfg(feature = "test_hw")]

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;
#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
#[path = "../../devlib-dpdk/tests/common/mod.rs"]
mod dpdk_common;

use core::ffi::c_void;
use core::ptr::{NonNull, null_mut};
use std::path::Path;

use common::range::Range;
use common::{Bound, no_standard_input, spdk};
use devlib::errno::EOPNOTSUPP;
use devlib::test_util::{Watch, absent};
use devlib_dpdk::{Eal, External, abi as dpdk_abi};
use devlib_spdk::{Env, RegisterError, Registration, RegistrationSpec, abi};
use worldports::{MapFlags, Os, Prot, World};
use worldports_host::observed;

const MIB2: usize = 2 << 20;
const GIB: usize = 1 << 30;

/// A private anonymous mapping of `len` bytes, with flags beyond those, or `None`.
fn anonymous(len: usize, more: libc::c_int) -> Option<NonNull<c_void>> {
    // SAFETY: a new private mapping, which touches nothing that exists.
    let map = unsafe {
        libc::mmap(
            null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | more,
            -1,
            0,
        )
    };
    if map == libc::MAP_FAILED {
        None
    } else {
        NonNull::new(map)
    }
}

/// The checks of a started PA-mode EAL, devlib-dpdk's refusal then SPDK's rule, and what they
/// found.
fn in_pa_mode<W: World>(
    w: &W,
    watch: &Watch,
    d: &dpdk_common::Bound<W>,
    s: &Bound<W>,
    eal: &Eal<W>,
) -> String {
    // devlib-dpdk: the program's memory is refused before any DPDK call.
    let mapping = w
        .os()
        .mmap_anon(MIB2, Prot::READ_WRITE, MapFlags::PRIVATE)
        .expect("2 MiB of the test's own");
    let before = watch.of("dpdk.rte_extmem_register").entered;
    let refused = External::register(d, eal, mapping, 4096).expect_err("PA mode is refused");
    assert_eq!(refused.error().raw_os_error(), Some(EOPNOTSUPP.get()));
    assert_eq!(
        watch.of("dpdk.rte_extmem_register").entered,
        before,
        "refused before any call"
    );
    drop(refused);

    let env = Env::over(s, eal).expect("SPDK's env layer over the PA-mode EAL");

    // Plain pages, kept off transparent huge pages: refused before SPDK is called.
    let plain = anonymous(3 * MIB2, 0).expect("6 MiB");
    let at = plain
        .as_ptr()
        .map_addr(|a| a.next_multiple_of(MIB2))
        .cast::<u8>();
    // SAFETY: the 4 MiB from `at` are inside the mapping.
    let advised = unsafe { libc::madvise(at.cast(), 2 * MIB2, libc::MADV_NOHUGEPAGE) };
    assert_eq!(advised, 0);
    // SAFETY: as above; the writes fault every page in, so each has a physical address.
    unsafe { at.write_bytes(0x5a, 2 * MIB2) };
    let spec = RegistrationSpec {
        at: NonNull::new(at).expect("mapped"),
        len: 2 * MIB2,
    };
    // SAFETY: the range is mapped and stays so until the end of this function; it is refused
    // before any call (plain pages break `new`'s contract in this mode, which is the point).
    let plain_answer = unsafe { Registration::new(s, &env, spec) };
    let (plain_page, plain_size) = match plain_answer {
        Err(RegisterError::NotHugePage {
            page, page_size, ..
        }) => (page, page_size),
        Ok(_) => panic!("plain pages were registered in PA mode"),
        Err(other) => panic!("the typed refusal of plain pages: {other}"),
    };
    assert_eq!((plain_page, plain_size), (at.addr(), Some(4096)));

    // A 1 GiB huge page: physically contiguous and aligned, so accepted at its physical address.
    let huge = anonymous(GIB, libc::MAP_HUGETLB | (30 << libc::MAP_HUGE_SHIFT));
    let accepted = huge.map(|huge| {
        let at = huge.as_ptr().cast::<u8>();
        // SAFETY: the page is the test's own; the write faults it in.
        unsafe { at.write_bytes(0, 4096) };
        let spec = RegistrationSpec {
            at: NonNull::new(at).expect("mapped"),
            len: 2 * MIB2,
        };
        // SAFETY: the range is a mapped huge page, unmapped only after the registration ends.
        let registered = unsafe { Registration::new(s, &env, spec) }.expect("a huge page's range");
        let mut len = u64::try_from(2 * MIB2).expect("4 MiB");
        // SAFETY: the range is registered; `len` is valid for a read and a write.
        let iova = unsafe { s.spdk_vtophys(at.cast_const().cast(), &raw mut len) };
        assert_ne!(iova, abi::SPDK_VTOPHYS_ERROR);
        assert_ne!(
            iova,
            at.addr() as u64,
            "a physical address, not the virtual one"
        );
        assert!(iova.is_multiple_of(MIB2 as u64));
        registered.unregister().expect("the last count");
        // SAFETY: the mapping is the test's own, and nothing refers to it.
        assert_eq!(unsafe { libc::munmap(huge.as_ptr(), GIB) }, 0);
        (iova, len)
    });
    // SAFETY: as above.
    assert_eq!(unsafe { libc::munmap(plain.as_ptr(), 3 * MIB2) }, 0);
    env.fini().expect("nothing holds the env layer");
    let accepted = accepted.map_or_else(
        || "no free 1 GiB huge page to try".to_owned(),
        |(iova, len)| {
            format!(
                "a 1 GiB huge page's first 4 MiB accepted at iova {iova:#x} ({len:#x} contiguous)"
            )
        },
    );
    format!(
        "pa mode: External::register refused EOPNOTSUPP with no DPDK call; plain pages \
         refused NotHugePage at {plain_page:#x} (4096-byte pages, asked of the kernel) with no \
         SPDK call; {accepted}"
    )
}

/// Whether this process may read physical addresses: `/proc/self/pagemap` gives page frame
/// numbers only to a holder of `CAP_SYS_ADMIN`.
fn reads_physical_addresses() -> bool {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let effective = status
        .lines()
        .find_map(|l| l.strip_prefix("CapEff:"))
        .and_then(|v| u64::from_str_radix(v.trim(), 16).ok())
        .unwrap_or(0);
    effective & (1 << 21) != 0
}

#[test]
fn physical_address_mode_is_refused_without_the_privilege_and_holds_both_owners_rules_with_it() {
    let var = |name: &str| std::env::var(name).ok();
    let (Some(port_pci), Some(ranges)) = (var("DEVLIB_DM_PORT"), var("NVME_DRIVE_RANGES")) else {
        return absent("no port and drive on vfio-pci (run tests/double_map.sh)");
    };
    let first = ranges.split(':').next().expect("a range file");
    let drive_pci = Range::read(Path::new(first)).expect("the range file").pci;
    let watch = Watch::family("dpdk");
    let w = observed! { observer: watch.clone() };
    let Some(d) = dpdk_common::dpdk(&w) else {
        return;
    };
    let Some(s) = spdk(&w) else { return };
    let privileged = reads_physical_addresses();
    no_standard_input();
    let args = [
        "--in-memory",
        "--no-telemetry",
        "--lcores",
        "0",
        "-m",
        "1024",
        "--iova-mode=pa",
        "-a",
        &port_pci,
        "-a",
        &drive_pci,
        "--log-level",
        "critical",
    ];
    // SAFETY: standard input is `/dev/null`, and no EAL is started in this process.
    let started = unsafe { Eal::init(&d, &args) };
    let said = match &started {
        Ok(eal) => format!("started, iova mode {:?}", eal.iova_mode()),
        Err(e) => format!("refused: {}", e.error()),
    };
    if privileged {
        println!("pa mode: with CAP_SYS_ADMIN the EAL {said}");
        let eal = started
            .as_ref()
            .expect("the EAL starts in PA mode with CAP_SYS_ADMIN");
        assert_eq!(eal.iova_mode(), dpdk_abi::rte_iova_mode::PA);
        println!("{}", in_pa_mode(&w, &watch, &d, &s, eal));
    } else {
        assert!(
            started.is_err(),
            "without CAP_SYS_ADMIN the EAL cannot run in PA mode"
        );
        println!("pa mode: without CAP_SYS_ADMIN the EAL {said}");
    }
    if let Ok(eal) = started {
        eal.cleanup().expect("nothing holds the EAL");
    }
}
