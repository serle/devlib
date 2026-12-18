// A slot's type is its catalogue's: a table that writes its entries' types has none.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut devlib_ibverbs::abi::ibv_context))]
struct T { #[devlib(node = "IBVERBS_1.1")] ibv_fork_init: unsafe extern "C" fn() -> i32 }
fn main() {}
