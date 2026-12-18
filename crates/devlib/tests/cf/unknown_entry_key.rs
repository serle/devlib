// An entry's keys are `node` and `since`: another is refused at the key.
#[devlib::table(library = devlib_ibverbs::Ibverbs)]
struct T {
    #[devlib(version = "IBVERBS_1.1")]
    ibv_reg_mr: unsafe extern "C" fn() -> i32,
}
fn main() {}
