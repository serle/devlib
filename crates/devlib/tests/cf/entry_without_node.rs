// A library that versions its symbols (Dlvsym) needs each entry's node.
#[devlib::table(library = devlib_ibverbs::Ibverbs)]
struct T { ibv_reg_mr: unsafe extern "C" fn() }
fn main() {}
