//! The library's files load as one set, on this machine: neither of SPDK's two files opens
//! alone, and one call that carries all ten members brings them in together, each soname
//! then with a handle of its own and nothing of the set in the global scope.
//!
//! Nothing of SPDK is called: the env layer is not started. Where SPDK is absent, the test
//! says so and passes.

use core::ffi::CStr;
use std::fs;

use devlib::test_util::{Seen, Watch, absent};
use devlib::{LoadError, Origin, Version};
use devlib_spdk::Spdk;
use worldports_host::observed;

/// The set as the declaration writes it: the two sonames, then what they need.
const MEMBERS: [&str; 21] = [
    "libspdk_env_dpdk.so.16.1",
    "libspdk_nvme.so.17.0",
    "libspdk_thread.so.12.0",
    "libspdk_init.so.7.0",
    "libspdk_rpc.so.8.0",
    "libspdk_bdev.so.19.0",
    "libspdk_dma.so.6.0",
    "librte_eal.so.26",
    "librte_mempool.so.26",
    "librte_ring.so.26",
    "librte_bus_pci.so.26",
    "libcrypto.so.3",
    "libssl.so.3",
    "libisal.so.2",
    "libisal_crypto.so.2",
    "libspdk_sock_posix.so.7.0",
    "libspdk_event_bdev.so.7.0",
    "libspdk_bdev_malloc.so.7.0",
    "libspdk_bdev_null.so.7.0",
    "libspdk_bdev_aio.so.7.0",
    "libspdk_bdev_nvme.so.8.0",
];

/// The files mapped into this process, by name.
fn mapped() -> String {
    fs::read_to_string("/proc/self/maps").expect("the process's own map")
}

/// Whether the process's global scope offers `name`: the loader itself is asked, beside
/// devlib.
#[expect(
    clippy::disallowed_methods,
    reason = "the test asks the loader itself, beside devlib"
)]
fn global(name: &CStr) -> bool {
    // SAFETY: the name is a C string, and the lookup loads nothing.
    !unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) }.is_null()
}

/// Whether `soname` opens by itself, as devlib opens a library with no set: now, and local.
#[expect(
    clippy::disallowed_methods,
    reason = "the test asks the loader itself, beside devlib"
)]
fn opens_alone(soname: &CStr) -> bool {
    // SAFETY: the name is a C string. A file that does not load runs no code of its own.
    !unsafe { libc::dlopen(soname.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) }.is_null()
}

#[test]
fn the_set_opens_in_one_call_and_shows_nothing_to_the_rest_of_the_process() {
    // Before anything of SPDK is in the process: neither file loads alone. Where the first is
    // not installed at all, so says the bind below.
    let before = mapped();
    assert!(!before.contains("libspdk_"), "nothing of SPDK is linked in");
    let alone = [c"libspdk_env_dpdk.so.16.1", c"libspdk_nvme.so.17.0"].map(opens_alone);

    let watch = Watch::family("loader");
    let w = observed! { observer: watch.clone() };
    let bound = match Spdk::open(&w) {
        Ok(bound) => bound,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent(&format!(
                "SPDK 26.01 is not installed, or a file of its set is not: {}",
                devlib_spdk::status(&w)
            ));
        }
        Err(other) => panic!("SPDK is installed and did not bind: {other}"),
    };
    assert_eq!(alone, [false, false], "each file needs the others");
    assert_eq!(bound.origin(), Origin::Opened);
    assert_eq!(
        bound.version(),
        Version::release("26.01"),
        "the release named"
    );

    // One call for the whole set, its members in the order declared; no file opened alone.
    assert_eq!(watch.of("loader.open_set"), Seen::ONCE);
    assert_eq!(watch.of("loader.open"), Seen::default());
    let lines = watch.lines();
    let set = lines
        .iter()
        .find(|line| line.contains("open_set"))
        .expect("the set's call");
    let mut from = 0;
    for member in MEMBERS {
        let at = set[from..]
            .find(member)
            .unwrap_or_else(|| panic!("{member} is a member, after the one before it: {set}"));
        from += at + member.len();
    }
    // Each member is asked of the link map before the set (is it there already?) and after it
    // (a soname's own handle; a needed file's object, which the set brought): the sonames,
    // then the needed files, each time. A pinned version calls no entry of the library.
    let order: Vec<&str> = watch
        .order()
        .into_iter()
        .map(|(entry, _)| entry)
        .filter(|entry| entry.contains("open") || entry.contains("in_process"))
        .collect();
    let opened_at = order
        .iter()
        .position(|entry| *entry == "loader.open_set")
        .expect("the set's call");
    assert_eq!(
        opened_at,
        MEMBERS.len(),
        "every member asked before: {order:?}"
    );
    assert_eq!(
        order.len() - opened_at - 1,
        MEMBERS.len(),
        "every member of the set asked after: {order:?}"
    );
    assert!(
        order
            .iter()
            .all(|entry| ["loader.open_set", "loader.in_process"].contains(entry)),
        "{order:?}"
    );
    // The other loader calls are lookups: the witnesses' probe of the process, and the object
    // each handle is.
    let told: Vec<&str> = watch.all().into_keys().collect();
    assert_eq!(
        told,
        [
            "loader.global_symbol",
            "loader.in_process",
            "loader.object_of",
            "loader.open_set",
        ]
    );

    // Every member is in the process, and so is what the members record (the RDMA libraries
    // the NVMe driver names). The one optional member is there where SPDK was built with it.
    let after = mapped();
    for member in MEMBERS {
        assert!(
            after.contains(member) || member == "libisal.so.2",
            "{member} is mapped"
        );
    }
    assert!(after.contains("libibverbs.so.1") && after.contains("libspdk_util.so"));
    // The object the set was opened through is a memory file, and no library on disk.
    assert!(!after.contains("devlib-spdk.so"));

    // Nothing of the set is in the global scope: not SPDK's names, not DPDK's, not OpenSSL's.
    for name in [
        c"spdk_env_init",
        c"spdk_nvme_connect",
        c"spdk_free",
        c"rte_eal_init",
        c"rte_mempool_create",
        c"EVP_sha256",
        c"ibv_open_device",
    ] {
        assert!(!global(name), "{name:?} is in the global scope");
    }

    let status = devlib_spdk::status(&w).to_string();
    assert_eq!(
        status.lines().next(),
        Some("libspdk_env_dpdk.so.16.1  found 26.01 (by soname)   ok")
    );
    assert!(
        !status.contains("left out"),
        "isa-l is installed here: {status}"
    );
    assert_eq!(
        watch.of("loader.open_set"),
        Seen::ONCE,
        "the status opened nothing"
    );
}
