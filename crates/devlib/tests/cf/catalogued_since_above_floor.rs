// A table over a catalogue of a getter library holds bare only what its floor covers.
#[devlib::table(library = devlib_cuda::Cuda, requires("cuda:init" = devlib::Version::number(3020)))]
struct T { cuInit: _, cuGreenCtxCreate: _ }
fn main() {}
