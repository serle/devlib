//! The library itself: four files of one ABI, and the release `rte_version` answers.

use devlib::decl::read::dotted;
use devlib::{Status, library};
use worldports::World;

library! {
    /// DPDK, ABI 26: `librte_eal.so.26`, `librte_ethdev.so.26`, `librte_mempool.so.26` and
    /// `librte_mbuf.so.26`.
    name: Dpdk,
    sonames: [
        "librte_eal.so.26",
        { soname: "librte_ethdev.so.26", witness: "rte_eth_dev_count_avail" },
        { soname: "librte_mempool.so.26", witness: "rte_mempool_free" },
        { soname: "librte_mbuf.so.26", witness: "rte_pktmbuf_pool_create" },
    ],
    // "DPDK 25.11.3": the reader takes the release after the leading text
    version: {
        function: "rte_version",
        read: dotted,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: minimum,
    resolve: dlsym,
    // ABI 26, the soname's, is 25.11's
    requires: [{ capability: "dpdk:abi", required: { release: "25.11.0" } }],
}

/// Binds DPDK in world `w` and returns what it was found as: its line of a status
/// report.
///
/// The library's own calls while it opens are told to `w`. A program over several families
/// lists them in one report, `devlib::report::<(Dpdk, ..)>(&w)`.
#[must_use]
pub fn status(w: &impl World) -> Status {
    devlib::status::<Dpdk>(w)
}
