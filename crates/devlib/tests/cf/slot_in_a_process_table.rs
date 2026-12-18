// A slot is read from a handle: a table resolved for the whole process cannot hold it.
#[devlib::table(library = devlib_ibverbs::Ibverbs)]
struct T { ibv_alloc_pd: _, post_send: _ }
fn main() {}
