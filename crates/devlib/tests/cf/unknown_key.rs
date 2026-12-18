// An unknown key is refused, at the key.
#[devlib::table(library = devlib_cuda::Cuda, floor = 12020)]
struct T { cuInit: unsafe extern "C" fn(u32) -> i32 }
fn main() {}
