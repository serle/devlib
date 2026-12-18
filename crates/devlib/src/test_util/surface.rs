//! A crate's public surface against its committed snapshot, taken with `cargo public-api`.

use std::collections::BTreeSet;
use std::process::Command;

use super::Skipped;

/// Why the snapshot cannot be taken here, if it cannot.
fn missing_tool() -> Option<&'static str> {
    let tool = Command::new("cargo")
        .args(["public-api", "--version"])
        .output();
    if !tool.is_ok_and(|o| o.status.success()) {
        return Some("cargo-public-api is not installed (`cargo install cargo-public-api`)");
    }
    let nightly = Command::new("rustup")
        .args(["run", "nightly", "rustc", "--version"])
        .output();
    if !nightly.is_ok_and(|o| o.status.success()) {
        return Some("no nightly toolchain for rustdoc JSON (`rustup toolchain install nightly`)");
    }
    None
}

fn diff(expected: &str, actual: &str) -> String {
    let old: BTreeSet<&str> = expected.lines().collect();
    let new: BTreeSet<&str> = actual.lines().collect();
    let removed = old.difference(&new).map(|l| format!("- {l}"));
    let added = new.difference(&old).map(|l| format!("+ {l}"));
    removed.chain(added).collect::<Vec<_>>().join("\n")
}

/// Compares a crate's public surface with the `public-api.txt` committed beside its manifest.
///
/// The crate is the one at `manifest_dir` (a test's `env!("CARGO_MANIFEST_DIR")`), built with
/// `features`. Any difference is a surface change, reviewed as one.
///
/// With `PUBLIC_API=overwrite` in the environment it writes the snapshot and compares nothing.
///
/// # Errors
///
/// [`Skipped`] where `cargo-public-api` or a nightly toolchain (for rustdoc JSON) is absent.
///
/// # Panics
///
/// Where the surface differs from the snapshot, with the lines that differ.
pub fn assert_public_api(manifest_dir: &str, features: &str) -> Result<(), Skipped> {
    if let Some(why) = missing_tool() {
        return Err(Skipped(why.to_owned()));
    }
    // Beside this build's own target directory, wherever that is.
    let target = std::env::var("CARGO_TARGET_DIR")
        .unwrap_or_else(|_| format!("{manifest_dir}/../../target"))
        + "/public-api";
    let manifest = format!("{manifest_dir}/Cargo.toml");
    let mut command = Command::new("cargo");
    // The manifest is named by the path this build was given, not found from a working
    // directory: a checkout reached through a link keeps its path dependencies' meaning.
    command.args(["public-api", "--manifest-path", &manifest, "-sss"]);
    command.args(["--color", "never"]);
    if !features.is_empty() {
        command.args(["--features", features]);
    }
    let output = command
        .env("CARGO_TARGET_DIR", target)
        .output()
        .expect("cargo public-api runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let actual = String::from_utf8(output.stdout).expect("utf-8");
    let path = format!("{manifest_dir}/public-api.txt");
    if std::env::var_os("PUBLIC_API").is_some_and(|v| v == "overwrite") {
        std::fs::write(&path, &actual).expect("write the snapshot");
        return Ok(());
    }
    let expected = std::fs::read_to_string(&path).expect("public-api.txt is committed");
    assert!(
        actual == expected,
        "the public API changed; review the diff and bless with PUBLIC_API=overwrite:\n{}",
        diff(&expected, &actual)
    );
    Ok(())
}
