// OPAE is report-only: its declaration resolves nothing, so no table builds over it.
#[devlib::table(library = devlib_opae::Opae)]
struct T { fpgaOpen: unsafe extern "C" fn() -> i32 }
fn main() {}
