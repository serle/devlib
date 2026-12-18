// A needed file is listed once.
devlib::library! {
    name: Block,
    sonames: [{ soname: "libblock.so.4", witness: "block_init" }],
    needs: ["libbase.so.26", { soname: "libbase.so.26", optional: true }],
    version: { pinned: "4.2" },
    compare: report,
}
fn main() {}
