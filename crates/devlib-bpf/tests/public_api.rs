//! The committed `cargo public-api` snapshot (`public-api.txt`) is the crate's surface: any
//! difference is a surface change, reviewed as one. Needs `cargo-public-api` and a nightly
//! toolchain (for rustdoc JSON); where either is absent, the test says so and passes.
//! `PUBLIC_API=overwrite cargo test --test public_api` blesses a new snapshot.

use devlib::test_util::{absent, assert_public_api};

#[test]
fn the_public_api_matches_the_snapshot() {
    if let Err(skipped) = assert_public_api(env!("CARGO_MANIFEST_DIR"), "") {
        absent(&skipped.to_string());
    }
}
