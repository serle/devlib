//! The committed `cargo public-api` snapshot (`public-api.txt`) is the surface: any difference
//! is a surface change, reviewed as one. Taken with `firmware`, the crate's full surface;
//! `fixtures` is hidden. Needs `cargo-public-api` and a nightly toolchain (for rustdoc JSON). `PUBLIC_API=overwrite cargo test --test public_api` blesses a new snapshot.

use devlib::test_util::{absent, assert_public_api};

/// Every feature that is surface.
const FEATURES: &str = "firmware";

#[test]
fn the_public_api_matches_the_snapshot() {
    if let Err(skipped) = assert_public_api(env!("CARGO_MANIFEST_DIR"), FEATURES) {
        absent(&skipped.to_string());
    }
}
