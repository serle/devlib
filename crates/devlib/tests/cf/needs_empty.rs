// A library whose files load alone leaves `needs` out.
devlib::library! {
    name: Block,
    sonames: [{ soname: "libblock.so.4", witness: "block_init" }],
    needs: [],
    version: { pinned: "4.2" },
    compare: report,
}
fn main() {}
