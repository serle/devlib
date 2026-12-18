// One table, as `tests/examples.rs`'s `Eth` with a row of its own: what `#[devlib::table]` expands to.
use devlib::Version;

#[devlib::table(library = devlib_dpdk::Dpdk, requires("dpdk:eth" = Version::release("25.11")))]
pub struct Eth {
    rte_eth_dev_count_avail: unsafe extern "C" fn() -> u16,
}

fn main() {}
