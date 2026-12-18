// An entry names its node once: a second `node` is refused at the key.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:reg-mr" = devlib::Version::node("IBVERBS_1.1")))]
struct T {
    #[devlib(node = "IBVERBS_1.1", node = "IBVERBS_1.1")]
    ibv_reg_mr: unsafe extern "C" fn() -> i32,
}
fn main() {}
