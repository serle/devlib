// The surface is flat: a type is named at the crate root, never at the module that defines it.
use devlib::binding::Binding;
use devlib::version::Version;

fn main() {
    let _: Option<(&Binding<devlib_dpdk::Dpdk>, Version)> = None;
}
