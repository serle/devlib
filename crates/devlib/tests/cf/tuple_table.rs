// A table's entries are named, each as its C symbol.
#[devlib::table(library = devlib_dpdk::Dpdk)]
struct T(unsafe extern "C" fn() -> *const u8);
fn main() {}
