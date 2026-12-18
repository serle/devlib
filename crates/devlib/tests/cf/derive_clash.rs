// The attribute derives Clone and Copy itself: a second derive is refused at it.
#[devlib::table(library = devlib_dpdk::Dpdk)]
#[derive(Clone, Debug)]
struct T { rte_version: unsafe extern "C" fn() -> *const u8 }
fn main() {}
