// A pinned version gives no function to probe the process with: the first soname names one.
devlib::library! {
    name: Block,
    sonames: ["libblock.so.4"],
    version: { pinned: "4.2" },
    compare: report,
}
fn main() {}
