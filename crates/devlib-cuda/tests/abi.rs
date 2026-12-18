//! The C types as declared here against the installed `cuda.h`: a probe built by the host's C
//! compiler prints each size, alignment, field offset and constant, and every line matches
//! what Rust has. Where the header or a compiler is absent, the test says so and passes.

use std::path::Path;

use devlib::test_util::{Headers, absent};
use devlib_cuda::abi::{HEADERS, TYPES};

#[test]
fn every_type_is_laid_out_as_the_installed_header_has_it() {
    let headers = Headers {
        family: "cuda",
        dir: Path::new(env!("CARGO_TARGET_TMPDIR")),
        headers: HEADERS,
        flags: &[],
    };
    match headers.layouts(&TYPES) {
        Ok(lines) => assert!(
            lines > 400,
            "the answer's codes alone are 97 lines, and there are 35 enumerations and 30 structures: {lines}"
        ),
        Err(skipped) => absent(&skipped.to_string()),
    }
}

/// The sizes the design measured with a C compiler, which hold with no header installed.
#[test]
fn the_structures_have_the_sizes_c_gives_them() {
    use devlib_cuda::abi;
    let sized = [
        ("CUmemLocation", size_of::<abi::CUmemLocation>(), 8),
        ("CUuuid", size_of::<abi::CUuuid>(), 16),
        ("CUmemAccessDesc", size_of::<abi::CUmemAccessDesc>(), 12),
        (
            "CUmemAllocationProp",
            size_of::<abi::CUmemAllocationProp>(),
            32,
        ),
        ("CUlaunchConfig", size_of::<abi::CUlaunchConfig>(), 56),
        ("CUlaunchAttribute", size_of::<abi::CUlaunchAttribute>(), 72),
        (
            "CUstreamBatchMemOpParams",
            size_of::<abi::CUstreamBatchMemOpParams>(),
            48,
        ),
        ("CUdevResource", size_of::<abi::CUdevResource>(), 144),
        (
            "CUDA_EXTERNAL_MEMORY_HANDLE_DESC",
            size_of::<abi::CUDA_EXTERNAL_MEMORY_HANDLE_DESC>(),
            104,
        ),
        (
            "CUDA_EXTERNAL_MEMORY_BUFFER_DESC",
            size_of::<abi::CUDA_EXTERNAL_MEMORY_BUFFER_DESC>(),
            88,
        ),
        (
            "CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC",
            size_of::<abi::CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC>(),
            96,
        ),
        (
            "CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS",
            size_of::<abi::CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS>(),
            144,
        ),
        (
            "CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS",
            size_of::<abi::CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS>(),
            144,
        ),
        (
            "CUDA_GRAPH_INSTANTIATE_PARAMS",
            size_of::<abi::CUDA_GRAPH_INSTANTIATE_PARAMS>(),
            32,
        ),
        (
            "CUgraphExecUpdateResultInfo",
            size_of::<abi::CUgraphExecUpdateResultInfo>(),
            24,
        ),
    ];
    for (name, ours, theirs) in sized {
        assert_eq!(ours, theirs, "{name}");
    }
    assert_eq!(align_of::<abi::CUdevResource>(), 4);
    assert_eq!(align_of::<abi::CUuuid>(), 1);
    assert_eq!(align_of::<abi::CUlaunchAttribute>(), 8);
}
