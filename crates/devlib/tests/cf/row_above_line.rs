// A row above its library's line can never be met: DOCA binds the 3.6 line.
use devlib::Version;
#[devlib::table(library = devlib_doca::Doca, requires("doca:x" = Version::release("3.7")))]
struct T { doca_buf_inventory_create: unsafe extern "C" fn() -> i32 }
fn main() {}
