// A table over a getter library names the version its signatures are written against.
#[devlib::table(library = devlib_cuda::Cuda)]
struct T { #[devlib(since = devlib::Version::number(2000))] cuInit: unsafe extern "C" fn(u32) -> i32 }
fn main() {}
