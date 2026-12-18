// An entry's `since` is at or below its table's highest row, so the floor covers it.
use devlib::Version;
#[devlib::table(library = devlib_cuda::Cuda, requires("cuda:init" = Version::number(12020)))]
struct T {
    #[devlib(since = Version::number(12040))]
    cuGreenCtxCreate: unsafe extern "C" fn() -> i32,
}
fn main() {}
