// Only a library that versions its symbols (Dlvsym) takes an entry's node.
#[devlib::table(library = devlib_dpdk::Dpdk)]
struct T {
    #[devlib(node = "DPDK_26")]
    rte_version: unsafe extern "C" fn() -> *const u8,
}
fn main() {}
