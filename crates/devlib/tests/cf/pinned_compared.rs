// A pinned version is named by the declaration and read from nothing, so nothing is compared.
devlib::library! {
    name: Block,
    sonames: [{ soname: "libblock.so.4", witness: "block_init" }],
    version: { pinned: "4.2" },
    compare: minimum,
    resolve: dlsym,
}
fn main() {}
