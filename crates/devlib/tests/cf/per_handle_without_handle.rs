// `per_handle` says what the table is read from.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(context = u32))]
struct T { poll_cq: _ }
fn main() {}
