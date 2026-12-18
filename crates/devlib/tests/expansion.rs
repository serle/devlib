//! The table attribute's expansion, snapshotted (`tests/expand/*.expanded.rs`): a change to
//! what `#[devlib::table]` generates shows as a diff. The expansion writes its `Clone` and `Copy`
//! itself, so the snapshot holds devlib's text only, never std's derive. Needs `cargo-expand`, and
//! runs under the toolchain `rust-toolchain.toml` pins, wherever the target directory is; under
//! `CI` a missing `cargo-expand` fails rather than skips. `MACROTEST=overwrite` blesses a new
//! snapshot.

/// The pinned toolchain, from `rust-toolchain.toml`'s `channel`.
fn pinned() -> &'static str {
    include_str!("../../../rust-toolchain.toml")
        .lines()
        .find_map(|l| l.strip_prefix("channel = "))
        .map(|c| c.trim_matches('"'))
        .expect("rust-toolchain.toml names a channel")
}

#[test]
fn the_table_attribute_expands_as_snapshotted() {
    let tool = std::process::Command::new("cargo")
        .args(["expand", "--version"])
        .output();
    if !tool.is_ok_and(|o| o.status.success()) {
        assert!(
            std::env::var_os("CI").is_none(),
            "cargo-expand is not installed (`cargo install cargo-expand`)"
        );
        eprintln!("skipped: cargo-expand is not installed (`cargo install cargo-expand`)");
        return;
    }
    // SAFETY: set before macrotest starts any process, and this binary's one test reads no
    // environment on another thread.
    unsafe { std::env::set_var("RUSTUP_TOOLCHAIN", pinned()) };
    macrotest::expand("tests/expand/*.rs");
}
