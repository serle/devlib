// A bound library is only what `open` returns.
fn main() {
    let forged = devlib::Binding::<devlib_cuda::Cuda> {};
}
