// A table takes no generic parameters: its entries are one library's C symbols.
#[devlib::table(library = devlib_dpdk::Dpdk)]
struct T<F: Copy> { rte_version: F }
fn main() {}
