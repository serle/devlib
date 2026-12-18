// A getter that takes a version is asked for each entry at the version the entry appeared in.
use devlib::Version;
#[devlib::table(library = devlib_cuda::Cuda, requires("cuda:init" = Version::number(12020)))]
struct T {
    cuInit: unsafe extern "C" fn(u32) -> i32,
}
fn main() {}
