// A table needs a library devlib declares: a type of the consumer's own is not one.
use std::ffi::c_int;
struct Mine;
#[devlib::table(library = Mine)]
struct T { acme_ring_open: unsafe extern "C" fn() -> c_int }
fn main() {}
