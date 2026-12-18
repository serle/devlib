// A missing key is refused.
#[devlib::table(requires())]
struct T { cuInit: unsafe extern "C" fn(u32) -> i32 }
fn main() {}
