// Every error the attribute finds is reported at once: an unknown key, and a tuple struct.
#[devlib::table(library = devlib_dpdk::Dpdk, floor = 2511)]
struct T(unsafe extern "C" fn() -> *const u8);
fn main() {}
