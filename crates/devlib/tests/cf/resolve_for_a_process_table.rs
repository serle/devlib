// Only a table marked `per_handle` is read from a handle.
use devlib_ibverbs::abi;
#[devlib::table(library = devlib_ibverbs::Ibverbs)]
struct Plain { ibv_alloc_pd: _ }
fn read<W: worldports::World>(verbs: &devlib_ibverbs::Bound<W, &'static Plain>, context: *mut abi::ibv_context) {
    let _ = unsafe { verbs.resolve_for::<Plain>(context) };
}
fn main() {}
