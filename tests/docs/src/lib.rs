//! The documents' lane: every Rust program in the README, the guide and the crates' READMEs is
//! compiled as a doc-test of this package, and `tests/links.rs` follows their links.
//!
//! ```text
//! cargo test -p docs
//! ```
//!
//! A program that needs a device is marked `no_run` in its document; the others run too, on a
//! machine with the device or without it.

/// One item a document, so that a failing program is reported under the document's name.
#[cfg(doctest)]
macro_rules! documents {
    ($($name:ident: $path:literal,)*) => { $(
        #[doc = include_str!(concat!("../../../", $path))]
        pub struct $name;
    )* };
}

#[cfg(doctest)]
documents! {
    Readme: "README.md",
    GuideLoadADriver: "docs/guide/01-load-a-driver.md",
    GuideErrorsAndRefusals: "docs/guide/02-errors-and-refusals.md",
    GuideShareMemory: "docs/guide/03-share-memory.md",
    GuideTestWithoutHardware: "docs/guide/04-test-without-hardware.md",
    GuideAddADriver: "docs/guide/05-add-a-driver.md",
    Core: "crates/devlib/README.md",
    Macros: "crates/devlib-macros/README.md",
    Doorbell: "crates/devlib-doorbell/README.md",
    Bpf: "crates/devlib-bpf/README.md",
    Cuda: "crates/devlib-cuda/README.md",
    Doca: "crates/devlib-doca/README.md",
    Dpdk: "crates/devlib-dpdk/README.md",
    Efvi: "crates/devlib-efvi/README.md",
    Ibverbs: "crates/devlib-ibverbs/README.md",
    Mlx5dv: "crates/devlib-mlx5dv/README.md",
    Nvml: "crates/devlib-nvml/README.md",
    Nvshmem: "crates/devlib-nvshmem/README.md",
    Opae: "crates/devlib-opae/README.md",
    Spdk: "crates/devlib-spdk/README.md",
    Vulkan: "crates/devlib-vulkan/README.md",
    Wayland: "crates/devlib-wayland/README.md",
    Xrt: "crates/devlib-xrt/README.md",
}
