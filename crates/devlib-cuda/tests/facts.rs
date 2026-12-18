//! The device's facts on the real GPU: what the sharing design reads to choose a path for
//! memory between the GPU, a network card and the host. Where the library or a device is
//! absent, the test says so and passes.

use devlib::LoadError;
use devlib::test_util::{Watch, absent};
use devlib_cuda::{Context, Facts};
use worldports_host::observed;

/// What a context and the facts take.
#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:context" = devlib::Version::number(11040)))]
struct Lib {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceGetUuid_v2: _,
    cuDevicePrimaryCtxRetain: _,
    cuDevicePrimaryCtxRelease_v2: _,
    cuCtxPushCurrent_v2: _,
    cuCtxPopCurrent_v2: _,
    cuDeviceGetAttribute: _,
}

#[test]
fn the_device_says_what_it_can_do() {
    let watch = Watch::family("cuda");
    let w = observed! { observer: watch.clone() };
    let lib = match Lib::resolve(&w) {
        Ok(lib) => lib,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libcuda.so.1 is not installed");
        }
        Err(other) => panic!("libcuda is installed and did not resolve: {other}"),
    };
    let context = match Context::primary(&lib, 0) {
        Ok(context) => context,
        Err(e) => return absent(&format!("no device: {e}")),
    };
    let facts = Facts::of(&lib, &context).expect("the facts");
    eprintln!("{facts:?}");
    assert_eq!(facts.uuid, context.uuid());
    // The A1000 on this host: a workstation part with VMM and dma-buf.
    assert!(facts.vmm && facts.dma_buf, "{facts:?}");
    assert_eq!(
        watch.of("cuda.cuDeviceGetAttribute").succeeded,
        9,
        "nine attributes"
    );
    context.release().expect("nothing holds it");
}
