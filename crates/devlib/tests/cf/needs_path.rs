// A needed file is a soname, which the loader finds as it finds the library's own; never a path.
devlib::library! {
    name: Block,
    sonames: [{ soname: "libblock.so.4", witness: "block_init" }],
    needs: ["/usr/lib/libbase.so.26"],
    version: { pinned: "4.2" },
    compare: report,
}
fn main() {}
