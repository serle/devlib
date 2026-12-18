// Only an entry asked of a getter that takes a version says the version it appeared in.
use devlib::Version;
#[devlib::table(library = devlib_dpdk::Dpdk)]
struct T {
    #[devlib(since = Version::release("25.11"))]
    rte_eal_init: unsafe extern "C" fn() -> i32,
}
fn main() {}
