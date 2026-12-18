// A capability is named once in a table: a second row of the same name is refused at its name.
#[devlib::table(library = devlib_cuda::Cuda, requires("cuda:init" = devlib::Version::number(12020), "cuda:init" = devlib::Version::number(12040)))]
struct T { #[devlib(since = devlib::Version::number(2000))] cuInit: unsafe extern "C" fn(u32) -> i32 }
fn main() {}
