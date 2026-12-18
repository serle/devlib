//! What the hot path compiles to in a release build: `examples/hot_path.rs`, as assembly. A
//! post is plain stores between two store fences, for either way to ring, a poll loads behind
//! one load fence, and
//! neither calls anything, divides, panics or takes a lock on the bus.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Compiles the example at `level` and answers its assembly.
fn assembly(level: &str) -> String {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("codegen-{level}"));
    let status = Command::new(env!("CARGO"))
        .args(["rustc", "--release", "--offline", "--quiet"])
        .args(["-p", "devlib-mlx5dv", "--example", "hot_path"])
        .args([
            "--manifest-path",
            concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
        ])
        .arg("--target-dir")
        .arg(&dir)
        .args(["--", "--emit=asm", "-Ccodegen-units=1"])
        .env("CARGO_PROFILE_RELEASE_OPT_LEVEL", level)
        .env_remove("RUSTFLAGS")
        .status()
        .expect("cargo runs");
    assert!(status.success(), "the example compiles");
    let written = newest(&dir).expect("the example's assembly");
    std::fs::read_to_string(written).expect("it is text")
}

/// The assembly last written under `dir`.
fn newest(dir: &Path) -> Option<PathBuf> {
    let mut found = Vec::new();
    let mut left = vec![dir.to_path_buf()];
    while let Some(dir) = left.pop() {
        for entry in std::fs::read_dir(dir).ok()?.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if path.is_dir() {
                left.push(path);
            } else if name.to_string_lossy().starts_with("hot_path")
                && path.extension().is_some_and(|e| e == "s")
            {
                found.push((entry.metadata().ok()?.modified().ok()?, path));
            }
        }
    }
    found.into_iter().max().map(|(_, path)| path)
}

/// The instructions of `function`, each without its operands' comments.
fn instructions<'a>(assembly: &'a str, function: &str) -> Vec<&'a str> {
    let label = format!("{function}:");
    let body: Vec<_> = assembly
        .lines()
        .skip_while(|line| *line != label)
        .skip(1)
        .take_while(|line| !line.starts_with(".Lfunc_end"))
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with(['.', '#']))
        .filter(|line| !line.ends_with(':'))
        .collect();
    assert!(!body.is_empty(), "{function} is in the assembly");
    body
}

/// How many of `body` are `what`.
fn count(body: &[&str], what: impl Fn(&str, &str) -> bool) -> usize {
    body.iter()
        .filter(|line| {
            let (op, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            what(op, rest.trim())
        })
        .count()
}

#[test]
fn a_post_is_stores_between_two_fences_and_a_poll_loads_behind_one() {
    for level in ["2", "3"] {
        let assembly = assembly(level);
        // Both ways to ring end up between the same two fences.
        for (function, stores, loads) in [
            ("hot_write_inline", 2, 0),
            ("hot_write", 2, 0),
            ("hot_atomic", 2, 0),
            ("hot_poll", 0, 1),
            ("hot_arm", 2, 0),
        ] {
            let body = instructions(&assembly, function);
            let left = count(&body, |op, to| {
                op.starts_with("call") || (op.starts_with('j') && !to.starts_with(".L"))
            });
            assert_eq!(left, 0, "{function} calls out:\n{}", body.join("\n"));
            let slow = count(&body, |op, _| {
                op.contains("div") || op == "lock" || op == "mfence" || op == "ud2"
            });
            assert_eq!(slow, 0, "{function}:\n{}", body.join("\n"));
            let fences = (
                count(&body, |op, _| op == "sfence"),
                count(&body, |op, _| op == "lfence"),
            );
            assert_eq!(fences, (stores, loads), "{function}:\n{}", body.join("\n"));
            println!(
                "codegen: {function} at {level}: {} instructions",
                body.len()
            );
        }
    }
}
