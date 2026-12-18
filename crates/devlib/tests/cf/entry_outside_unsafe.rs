// A table entry is a foreign function: it is called inside `unsafe`.
use worldports_host::Host;
use std::ffi::{c_uint, c_void};
use devlib::Version;
#[devlib::table(library = devlib_cuda::Cuda, requires("cuda:host-register" = Version::number(12020)))]
struct Api { #[devlib(since = Version::number(4000))] cuMemHostRegister: unsafe extern "C" fn(*mut c_void, usize, c_uint) -> i32 }
fn main() {
    let (ptr, len) = (std::ptr::null_mut::<c_void>(), 0);
    let api = Api::resolve(&Host).unwrap();
    let status = (api.cuMemHostRegister)(ptr, len, 0);
}
