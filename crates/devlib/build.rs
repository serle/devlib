//! `links = "devlib"` (one devlib per binary) needs a build script.
//! Under the test-only feature `fixtures` it also builds the C fixture libraries of
//! `tests/fixtures/c` with the system C compiler:
//!
//! - `libfxtick.so.1.2.0` (soname `libfxtick.so.1`) and its link, and three static archives of
//!   it: `libfxtick.a`, `libfxtick_hidden.a` (hidden visibility: never exported) and
//!   `libfxtick_partial.a` (hidden but for its version function);
//! - `libfxold.so.1`, a library without its version function;
//! - `libfxnode.so.1.4.27.0` (soname `libfxnode.so.1`, nodes `FXNODE_*`) and `libfxnode.a`,
//!   and `libfxnode2.so.1`, the same code under a file name with no release in it;
//! - `libfxgpa.so.1`, entries through a getter; `libfxpair_a.so.1` and `libfxpair_b.so.1`;
//! - `libfxdep.so.1`, whose version function only its dependency `libfxdep_base.so.1` defines,
//!   and `libfxndep.so.1`, whose newest node's witness only its dependency
//!   `libfxndep_base.so.1` defines;
//! - `libfxlie.so`, a preload whose version function lies, and `libfxshadow.so`, which defines
//!   `fxtick` under another soname;
//! - `libfxbroken.so.1`, which cannot load: its dependency `libfxgone.so.1` is removed once it
//!   is linked;
//! - `libfxset_env.so.1` and `libfxset_nvme.so.1`, which use each other's symbols and
//!   `libfxset_sum.so.1`'s and record none of it, so neither opens alone; and
//!   `libfxset_short.so.1`, which uses a symbol of a file that is never built
//!   (`libfxset_gone.so.1`).
//!
//! The tests find the libraries through a run path. Four test binaries link a static archive
//! into themselves (`#[link(kind = "static")]`, from the search path given here); every test
//! binary exports `fxtick*` and `fxnode*`, which a hidden symbol escapes.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

fn run(dir: &Path, program: &str, args: &[&str]) {
    let status = Command::new(program)
        .current_dir(dir)
        .args(args)
        .status()
        .unwrap_or_else(|e| panic!("`{program}` runs: {e}"));
    assert!(status.success(), "{program} {args:?} failed");
}

fn link(dir: &Path, target: &str, name: &str) {
    let path = dir.join(name);
    let _ = fs::remove_file(&path);
    std::os::unix::fs::symlink(target, path).expect("symlink");
}

fn fixtures() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let src = root.join("tests/fixtures/c");
    let out = PathBuf::from(env::var("OUT_DIR").expect("set by cargo")).join("fixtures");
    fs::create_dir_all(&out).expect("mkdir");
    let c = |name: &str| src.join(name).to_str().expect("UTF-8 path").to_owned();
    let shared = |source: &str, soname: &str, file: &str, extra: &[&str]| {
        let soname = format!("-Wl,-soname,{soname}");
        let mut args = vec!["-O2", "-fPIC", "-shared", &soname];
        args.extend_from_slice(extra);
        args.extend_from_slice(&[source, "-o", file]);
        run(&out, "cc", &args);
    };
    let archive = |source: &str, define: &[&str], name: &str| {
        let object = format!("{name}.o");
        let mut args = vec!["-O2", "-fPIC", "-c"];
        args.extend_from_slice(define);
        args.extend_from_slice(&[source, "-o", &object]);
        run(&out, "cc", &args);
        let _ = fs::remove_file(out.join(name));
        run(&out, "ar", &["rcs", name, &object]);
    };

    shared(&c("fxtick.c"), "libfxtick.so.1", "libfxtick.so.1.2.0", &[]);
    link(&out, "libfxtick.so.1.2.0", "libfxtick.so.1");
    archive(&c("fxtick.c"), &[], "libfxtick.a");
    archive(
        &c("fxtick.c"),
        &["-fvisibility=hidden"],
        "libfxtick_hidden.a",
    );
    let partial = ["-fvisibility=hidden", "-DFXTICK_VERSION_VISIBLE"];
    archive(&c("fxtick.c"), &partial, "libfxtick_partial.a");

    shared(&c("fxold.c"), "libfxold.so.1", "libfxold.so.1", &[]);

    let map = format!("-Wl,--version-script={}", c("fxnode.map"));
    shared(
        &c("fxnode.c"),
        "libfxnode.so.1",
        "libfxnode.so.1.4.27.0",
        &[&map],
    );
    link(&out, "libfxnode.so.1.4.27.0", "libfxnode.so.1");
    archive(&c("fxnode.c"), &["-DFXNODE_STATIC"], "libfxnode.a");
    // The same library under a file name that carries no release.
    shared(
        &c("fxnode.c"),
        "libfxnode2.so.1",
        "libfxnode2.so.1",
        &[&map],
    );

    shared(&c("fxgpa.c"), "libfxgpa.so.1", "libfxgpa.so.1", &[]);
    shared(
        &c("fxpair_a.c"),
        "libfxpair_a.so.1",
        "libfxpair_a.so.1",
        &[],
    );
    shared(
        &c("fxpair_b.c"),
        "libfxpair_b.so.1",
        "libfxpair_b.so.1",
        &[],
    );
    // Two libraries whose dependency defines what their declaration looks up through their
    // handle: libfxdep's version function, and libfxndep's newest node's witness. Each finds its
    // dependency beside it.
    let beside = ["-Wl,--no-as-needed", "-Wl,-rpath,$ORIGIN", "-L."];
    shared(
        &c("fxdep_base.c"),
        "libfxdep_base.so.1",
        "libfxdep_base.so.1",
        &[],
    );
    shared(
        &c("fxdep.c"),
        "libfxdep.so.1",
        "libfxdep.so.1",
        &[&beside[..], &["-l:libfxdep_base.so.1"]].concat(),
    );
    let map = format!("-Wl,--version-script={}", c("fxndep_base.map"));
    shared(
        &c("fxndep_base.c"),
        "libfxndep_base.so.1",
        "libfxndep_base.so.1",
        &[&map],
    );
    let map = format!("-Wl,--version-script={}", c("fxndep.map"));
    shared(
        &c("fxndep.c"),
        "libfxndep.so.1",
        "libfxndep.so.1",
        &[&beside[..], &[map.as_str(), "-l:libfxndep_base.so.1"]].concat(),
    );

    // A library whose file is there and whose dependency is not: built against libfxgone.so.1,
    // which is then removed.
    shared(&c("fxgone.c"), "libfxgone.so.1", "libfxgone.so.1", &[]);
    shared(
        &c("fxbroken.c"),
        "libfxbroken.so.1",
        "libfxbroken.so.1",
        &[&beside[..], &["-l:libfxgone.so.1"]].concat(),
    );
    fs::remove_file(out.join("libfxgone.so.1")).expect("remove libfxgone.so.1");

    // Files that load only as one set: each is linked with what it uses left undefined and
    // unrecorded, as a vendor's files built for one link line are.
    for name in ["env", "nvme", "sum", "short"] {
        let soname = format!("libfxset_{name}.so.1");
        shared(&c(&format!("fxset_{name}.c")), &soname, &soname, &[]);
    }

    shared(&c("fxlie.c"), "libfxlie.so", "libfxlie.so", &[]);
    shared(&c("fxshadow.c"), "libfxshadow.so", "libfxshadow.so", &[]);

    // Every test file, so a new test binary gets its link arguments.
    println!("cargo::rerun-if-changed=tests");
    let dir = out.to_str().expect("UTF-8 path");
    println!("cargo::rustc-env=DEVLIB_FIXTURES={dir}");
    // Cargo refuses a test link argument for a package without a test target.
    let has_tests = fs::read_dir(root.join("tests")).is_ok_and(|d| {
        d.flatten()
            .any(|e| e.path().extension().is_some_and(|x| x == "rs"))
    });
    if !has_tests {
        return;
    }
    println!("cargo::rustc-link-arg-tests=-Wl,-rpath,{dir}");
    println!("cargo::rustc-link-search=native={dir}");
    // `fxset*`: a test binary that defines the set's witnesses itself stands for a program
    // with a static copy of a pinned library.
    for pattern in ["fxtick*", "fxnode*", "fxset*"] {
        println!("cargo::rustc-link-arg-tests=-Wl,--export-dynamic-symbol={pattern}");
    }
}

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if env::var_os("CARGO_FEATURE_FIXTURES").is_some() {
        fixtures();
    }
}
