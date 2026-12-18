// An entry is `unsafe extern "C" fn`: a safe function pointer would let safe code call foreign code.
use devlib::Version;
#[devlib::table(library = devlib_cuda::Cuda, requires("cuda:init" = Version::number(12020)))]
struct T { #[devlib(since = devlib::Version::number(2000))] cuInit: extern "C" fn(u32) -> i32 }
fn main() {}
