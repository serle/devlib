//! The library itself: seven files of SPDK 26.01 that load only as one set with the files they
//! use, and the release the declaration names.

use devlib::{Status, library};
use worldports::World;

library! {
    /// SPDK 26.01: the env layer, `libspdk_env_dpdk.so.16.1`, and the NVMe driver,
    /// `libspdk_nvme.so.17.0`; for a program that goes through SPDK's block devices, its
    /// threads, subsystems, RPC state and bdev layer; and its memory domains,
    /// `libspdk_dma.so.6.0`, which the NVMe driver records.
    name: Spdk,
    sonames: [
        { soname: "libspdk_env_dpdk.so.16.1", witness: "spdk_env_init" },
        { soname: "libspdk_nvme.so.17.0", witness: "spdk_nvme_connect" },
        { soname: "libspdk_thread.so.12.0", witness: "spdk_thread_poll" },
        { soname: "libspdk_init.so.7.0", witness: "spdk_subsystem_init" },
        { soname: "libspdk_rpc.so.8.0", witness: "spdk_rpc_set_state" },
        { soname: "libspdk_bdev.so.19.0", witness: "spdk_bdev_open_ext" },
        { soname: "libspdk_dma.so.6.0", witness: "spdk_memory_domain_create" },
    ],
    // What SPDK's files use and carry no record of, found by opening each file alone and by
    // listing the names each uses that none of its recorded files defines: the env layer uses
    // DPDK (the four files) and OpenSSL; the NVMe driver uses the env layer and libcrypto;
    // libspdk_util, which both record, uses the env layer, libcrypto and, where SPDK was
    // built with it, isa-l; libspdk_accel, which the bdev layer records, uses isa-l and
    // isa-l's crypto file the same way. No file refers to the socket module: it registers itself when
    // loaded, and the TCP transport needs one to exist. The RDMA libraries are recorded by
    // the NVMe driver and arrive with it. Nor does any file refer to the bdev subsystem or
    // to a kind of bdev: each registers itself when loaded, the subsystem for
    // `spdk_subsystem_init` to start and each kind for a configuration to make a bdev of.
    // The uring kind is left out: its file uses liburing and records nothing of it, and
    // is built only where SPDK was configured with it.
    needs: [
        "librte_eal.so.26",
        "librte_mempool.so.26",
        "librte_ring.so.26",
        "librte_bus_pci.so.26",
        "libcrypto.so.3",
        "libssl.so.3",
        { soname: "libisal.so.2", optional: true },
        { soname: "libisal_crypto.so.2", optional: true },
        "libspdk_sock_posix.so.7.0",
        "libspdk_event_bdev.so.7.0",
        "libspdk_bdev_malloc.so.7.0",
        "libspdk_bdev_null.so.7.0",
        "libspdk_bdev_aio.so.7.0",
        "libspdk_bdev_nvme.so.8.0",
    ],
    // SPDK's files export no version: the release is the one these sonames belong to
    version: { pinned: "26.01" },
    compare: report,
    resolve: dlsym,
}

/// Binds SPDK in world `w` and returns what it was found as: its line of a status
/// report.
///
/// The library's own calls while it opens are told to `w`. A program over several families
/// lists them in one report, `devlib::report::<(Spdk, ..)>(&w)`.
#[must_use]
pub fn status(w: &impl World) -> Status {
    devlib::status::<Spdk>(w)
}
