// A row of a line library is major.minor: DOCA's third field is a build number, never compared.
use devlib::Version;
#[devlib::table(library = devlib_doca::Doca, requires("doca:x" = Version::release("3.6.5")))]
struct T { doca_buf_inventory_create: unsafe extern "C" fn() -> i32 }
fn main() {}
