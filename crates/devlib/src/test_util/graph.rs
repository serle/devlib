//! A family's place in the dependency graph, asked of Cargo: that it builds alone.

use std::env;
use std::process::Command;

/// One package of a graph: its name, and the features it is built with.
struct Package {
    name: String,
    features: Vec<String>,
}

/// What `cargo tree -p package -e edges` lists, each package once.
fn tree(package: &str, edges: &str, depth: Option<&str>) -> Vec<Package> {
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let mut command = Command::new(cargo);
    command.args(["tree", "-p", package, "-e", edges]);
    command.args(["--prefix", "none", "-f", "{p}|{f}"]);
    if let Some(depth) = depth {
        command.args(["--depth", depth]);
    }
    let said = command.output().expect("cargo runs");
    assert!(
        said.status.success(),
        "cargo tree -p {package}: {}",
        String::from_utf8_lossy(&said.stderr)
    );
    let mut packages: Vec<Package> = Vec::new();
    for line in String::from_utf8_lossy(&said.stdout).lines() {
        let (named, features) = line.split_once('|').unwrap_or((line, ""));
        let Some(name) = named.split_whitespace().next() else {
            continue;
        };
        if packages.iter().all(|p| p.name != name) {
            packages.push(Package {
                name: name.to_owned(),
                features: features
                    .split(',')
                    .map(str::trim)
                    .filter(|f| !f.is_empty() && !f.ends_with("(*)"))
                    .map(str::to_owned)
                    .collect(),
            });
        }
    }
    packages
}

/// The names in `packages` that are another family's and not one of `beside`: a `devlib-`
/// crate that is neither `family` nor the macros.
fn other_families<'a>(packages: &'a [Package], family: &str, beside: &[&str]) -> Vec<&'a str> {
    packages
        .iter()
        .map(|p| p.name.as_str())
        .filter(|name| {
            name.starts_with("devlib-")
                && *name != family
                && *name != "devlib-macros"
                && !beside.contains(name)
        })
        .collect()
}

/// Asserts that the family crate `family` (`"devlib-cuda"`) builds alone:
///
/// - what it depends on itself is the core, worldports and `thiserror`, and nothing else;
/// - no other family is in its graph, for a program's build or for its tests';
/// - it turns on no feature of the core, so a program that names one family builds the core
///   as it would with none.
///
/// A family crate calls it from a test of its own, so that `cargo test -p <family>` checks it.
///
/// # Panics
///
/// Where one of the three does not hold, naming what was found.
pub fn assert_builds_alone(family: &str) {
    assert_builds_beside(family, &[]);
}

/// Asserts what [`assert_builds_alone`] does, with the families `beside` allowed.
///
/// `family` may depend on them, and on nothing else that is another family's: devlib-spdk on
/// devlib-dpdk, whose EAL its env layer runs over.
///
/// # Panics
///
/// As [`assert_builds_alone`].
pub fn assert_builds_beside(family: &str, beside: &[&str]) {
    let direct = tree(family, "normal", Some("1"));
    let unexpected: Vec<&str> = direct
        .iter()
        .map(|p| p.name.as_str())
        .filter(|name| {
            ![family, "devlib", "worldports", "thiserror"].contains(name) && !beside.contains(name)
        })
        .collect();
    assert!(
        unexpected.is_empty(),
        "{family} depends on more than the core, worldports and thiserror: {unexpected:?}"
    );
    let normal = tree(family, "normal", None);
    let with_tests = tree(family, "normal,build,dev", None);
    for (graph, what) in [
        (&normal, "a program's build"),
        (&with_tests, "its tests' build"),
    ] {
        let others = other_families(graph, family, beside);
        assert!(
            others.is_empty(),
            "{family} brings another family into {what}: {others:?}"
        );
    }
    let core = normal
        .iter()
        .find(|p| p.name == "devlib")
        .unwrap_or_else(|| panic!("{family} does not depend on the core"));
    let turned_on: Vec<&str> = core
        .features
        .iter()
        .map(String::as_str)
        .filter(|feature| *feature != "default")
        .collect();
    assert!(
        turned_on.is_empty(),
        "{family} turns on features of the core: {turned_on:?}"
    );
}
