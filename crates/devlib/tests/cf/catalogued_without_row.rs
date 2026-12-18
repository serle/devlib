// With no row, the floor is the oldest node the library lists.
#[devlib::table(library = devlib_ibverbs::Ibverbs)]
struct T { ibv_reg_mr: _, ibv_reg_dmabuf_mr: _ }
fn main() {}
