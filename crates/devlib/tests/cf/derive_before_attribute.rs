// A derive written before the attribute is applied to its output, which the attribute cannot
// see: the clash is the compiler's E0119, at the attribute.
#[derive(Clone)]
#[devlib::table(library = devlib_dpdk::Dpdk)]
struct T { rte_version: unsafe extern "C" fn() -> *const u8 }
fn main() {}
