// A table over a catalogue holds bare only what its floor covers.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:verbs" = devlib::Version::node("IBVERBS_1.1")))]
struct T { ibv_reg_mr: _, ibv_reg_mr_iova2: _ }
fn main() {}
