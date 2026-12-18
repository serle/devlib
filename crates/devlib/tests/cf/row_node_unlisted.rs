// A row's node is one its library lists, or the found version could never meet it.
use devlib::Version;
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:x" = Version::node("IBVERBS_1.14")))]
struct T {
    #[devlib(node = "IBVERBS_1.1")]
    ibv_reg_mr: unsafe extern "C" fn() -> i32,
}
fn main() {}
