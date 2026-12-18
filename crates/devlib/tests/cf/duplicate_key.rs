// Each key is given once: a second `library` is refused at the second key.
#[devlib::table(library = devlib_dpdk::Dpdk, library = devlib_doca::Doca)]
struct T { rte_version: unsafe extern "C" fn() -> *const u8 }
fn main() {}
