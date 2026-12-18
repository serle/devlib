//! A non-PIE executable (built with `-C relocation-model=static`) linked against libfxtick that
//! takes `fxtick_version`'s address in its code: the linker gives it a canonical PLT entry, an
//! undefined symbol of the executable's own, which `dlsym(RTLD_DEFAULT, …)` answers in place of
//! the library's definition. Prints where the process's lookup landed, then the binding.

use core::ffi::c_int;

use devlib::__private::fixtures::{FxTick, harness};
use worldports_host::Host;

#[link(name = "libfxtick.so.1", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn fxtick_version(out: *mut c_int) -> c_int;
}

fn main() {
    let taken = core::hint::black_box(fxtick_version as unsafe extern "C" fn(*mut c_int) -> c_int);
    let found = harness::via_main_program(&Host, c"fxtick_version").expect("the process finds it");
    println!(
        "taken in executable {}",
        harness::in_executable(&Host, taken as *const _)
    );
    println!("found in executable {}", harness::in_executable(&Host, found));
    match FxTick::open(&Host) {
        Ok(b) => println!("open {:?} {}", b.origin(), b.version()),
        Err(e) => println!("open {e}"),
    }
}
