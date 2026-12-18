// An entry takes at most 12 arguments: a thirteenth is refused, with the limit named.
use devlib::Version;
#[devlib::table(library = devlib_cuda::Cuda, requires("cuda:x" = Version::number(12020)))]
struct T {
    #[devlib(since = Version::number(4000))]
    cuLaunchKernel: unsafe extern "C" fn(u8, u8, u8, u8, u8, u8, u8, u8, u8, u8, u8, u8, u8) -> i32,
}
fn main() {}
