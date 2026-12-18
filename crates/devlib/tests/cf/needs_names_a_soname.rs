// A file of the library's own is in its set already: `needs` lists the others.
devlib::library! {
    name: Block,
    sonames: [{ soname: "libblock.so.4", witness: "block_init" }],
    needs: ["libblock.so.4"],
    version: { pinned: "4.2" },
    compare: report,
}
fn main() {}
