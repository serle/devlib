// A row has its library's version shape: CUDA's version is a number, not a release.
use devlib::Version;
#[devlib::table(library = devlib_cuda::Cuda, requires("cuda:x" = Version::release("12.2")))]
struct T { #[devlib(since = devlib::Version::number(2000))] cuInit: unsafe extern "C" fn(u32) -> i32 }
fn main() {}
