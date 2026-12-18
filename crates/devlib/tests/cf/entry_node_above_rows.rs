// An entry's node is at or below its table's highest row, so the floor covers it.
use devlib::Version;
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:reg-mr" = Version::node("IBVERBS_1.1")))]
struct T {
    #[devlib(node = "IBVERBS_1.12")]
    ibv_reg_dmabuf_mr: unsafe extern "C" fn() -> i32,
}
fn main() {}
