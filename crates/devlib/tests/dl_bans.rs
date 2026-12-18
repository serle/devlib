//! Only devlib's `dl` module opens a library, and devlib holds itself to the bans it
//! asks of every consumer; nothing calls `dlclose`. Each canary sits under its
//! own `#[expect]`, so a ban that stops resolving leaves its expectation unfulfilled under
//! `clippy -D warnings`; each call is harmless (the main program's handle, a lookup of `malloc`,
//! libc reopened). The world's loader's five doors are banned by their trait paths, and each has
//! two canaries: one through a generic `impl Loader`, as a library generic over its world calls
//! it, and one through `Host`'s own loader. `disallowed-methods` cannot see a function declared
//! in the crate's own `extern` block, so a source scan refuses those everywhere but `src/dl.rs`.

use std::path::{Path, PathBuf};
use std::ptr;

use worldports::{LoadFlags, Loader, World};
use worldports_host::Host;

/// The loader's entry points: the ones the bans name, as the scan looks for them.
const LOADER: [&str; 5] = ["dlopen", "dlmopen", "dlsym", "dlvsym", "dlclose"];

#[test]
fn dlopen_is_banned() {
    #[expect(clippy::disallowed_methods, reason = "the canary of the dlopen ban")]
    // SAFETY: a null filename asks for the main program's handle; nothing is loaded.
    let handle = unsafe { libc::dlopen(ptr::null(), libc::RTLD_NOW) };
    assert!(!handle.is_null());
}

#[test]
fn dlmopen_is_banned() {
    #[expect(clippy::disallowed_methods, reason = "the canary of the dlmopen ban")]
    // SAFETY: a null filename in the base namespace names the main program; nothing is loaded.
    let handle = unsafe { libc::dlmopen(libc::LM_ID_BASE, ptr::null(), libc::RTLD_NOW) };
    let _ = handle;
}

#[test]
fn dlsym_is_banned() {
    #[expect(clippy::disallowed_methods, reason = "the canary of the dlsym ban")]
    // SAFETY: a lookup by a NUL-terminated name in the default search order; nothing is called.
    let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"malloc".as_ptr()) };
    assert!(!found.is_null());
}

#[test]
fn dlvsym_is_banned() {
    #[expect(clippy::disallowed_methods, reason = "the canary of the dlvsym ban")]
    // SAFETY: a versioned lookup by NUL-terminated names; nothing is called.
    let found = unsafe {
        libc::dlvsym(
            libc::RTLD_DEFAULT,
            c"malloc".as_ptr(),
            c"GLIBC_2.2.5".as_ptr(),
        )
    };
    let _ = found;
}

#[test]
fn dlclose_is_banned() {
    #[expect(
        clippy::disallowed_methods,
        reason = "the handle the dlclose canary closes"
    )]
    // SAFETY: a null filename asks for the main program's handle; nothing is loaded.
    let handle = unsafe { libc::dlopen(ptr::null(), libc::RTLD_NOW) };
    assert!(!handle.is_null());
    #[expect(clippy::disallowed_methods, reason = "the canary of the dlclose ban")]
    // SAFETY: the main program is never unloaded; closing drops the count this test's open took.
    let status = unsafe { libc::dlclose(handle) };
    assert_eq!(status, 0);
}

#[test]
fn libloading_library_new_is_banned() {
    #[expect(
        clippy::disallowed_methods,
        reason = "the canary of the libloading ban"
    )]
    // SAFETY: libc is already mapped; opening it again runs no constructor.
    let libc = unsafe { libloading::Library::new("libc.so.6") };
    assert!(libc.is_ok());
}

/// Opens libc, already mapped, through any world's loader: the generic call a library makes.
fn open_through(l: &impl Loader) {
    #[expect(
        clippy::disallowed_methods,
        reason = "the canary of the Loader::open ban"
    )]
    // SAFETY: libc is already mapped; opening it again runs no constructor.
    let libc = unsafe { l.open(c"libc.so.6", LoadFlags::standard()) };
    assert!(libc.is_ok());
    #[expect(
        clippy::disallowed_methods,
        reason = "the canary of the Loader::open_set ban"
    )]
    // SAFETY: both are the C library's own files, already mapped or built to load into any
    // process; a set's list object holds no code.
    let set = unsafe { l.open_set(&[c"libm.so.6", c"libc.so.6"], LoadFlags::standard()) };
    assert!(set.is_ok());
}

/// Looks `malloc` up four ways through any world's loader.
fn lookups_through(l: &impl Loader) {
    let main = l.main_program();
    #[expect(
        clippy::disallowed_methods,
        reason = "the canary of the Loader::symbol ban"
    )]
    let found = l.symbol(main, c"malloc");
    assert!(found.is_some());
    #[expect(
        clippy::disallowed_methods,
        reason = "the canary of the Loader::versioned_symbol ban"
    )]
    let found = l.versioned_symbol(main, c"malloc", c"GLIBC_2.2.5");
    let _ = found;
    #[expect(
        clippy::disallowed_methods,
        reason = "the canary of the Loader::global_symbol ban"
    )]
    let found = l.global_symbol(c"malloc");
    assert!(found.is_some());
    #[expect(
        clippy::disallowed_methods,
        reason = "the canary of the Loader::global_versioned_symbol ban"
    )]
    let found = l.global_versioned_symbol(c"malloc", c"GLIBC_2.2.5");
    let _ = found;
}

#[test]
fn the_loaders_doors_are_banned_through_a_generic_loader() {
    open_through(Host.loader());
    lookups_through(Host.loader());
}

#[test]
fn the_loaders_doors_are_banned_through_hosts_own_loader() {
    let l = Host.loader();
    #[expect(
        clippy::disallowed_methods,
        reason = "the canary of the Loader::open ban"
    )]
    // SAFETY: libc is already mapped; opening it again runs no constructor.
    let libc = unsafe { l.open(c"libc.so.6", LoadFlags::standard()) };
    assert!(libc.is_ok());
    #[expect(
        clippy::disallowed_methods,
        reason = "the canary of the Loader::open_set ban"
    )]
    // SAFETY: both are the C library's own files, already mapped or built to load into any
    // process; a set's list object holds no code.
    let set = unsafe { l.open_set(&[c"libm.so.6", c"libc.so.6"], LoadFlags::standard()) };
    assert!(set.is_ok());
    let main = l.main_program();
    #[expect(
        clippy::disallowed_methods,
        reason = "the canary of the Loader::symbol ban"
    )]
    let found = l.symbol(main, c"malloc");
    assert!(found.is_some());
    #[expect(
        clippy::disallowed_methods,
        reason = "the canary of the Loader::versioned_symbol ban"
    )]
    let found = l.versioned_symbol(main, c"malloc", c"GLIBC_2.2.5");
    let _ = found;
    #[expect(
        clippy::disallowed_methods,
        reason = "the canary of the Loader::global_symbol ban"
    )]
    let found = l.global_symbol(c"malloc");
    assert!(found.is_some());
    #[expect(
        clippy::disallowed_methods,
        reason = "the canary of the Loader::global_versioned_symbol ban"
    )]
    let found = l.global_versioned_symbol(c"malloc", c"GLIBC_2.2.5");
    let _ = found;
}

/// The banned paths, in the core's `clippy.toml`.
#[test]
fn clippy_toml_bans_the_twelve() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../clippy.toml");
    let text = std::fs::read_to_string(&file).expect("clippy.toml");
    let missing: Vec<_> = [
        "libc::dlopen",
        "libc::dlmopen",
        "libc::dlsym",
        "libc::dlvsym",
        "libloading::Library::new",
        "libc::dlclose",
        "worldports::Loader::open",
        "worldports::Loader::open_set",
        "worldports::Loader::symbol",
        "worldports::Loader::versioned_symbol",
        "worldports::Loader::global_symbol",
        "worldports::Loader::global_versioned_symbol",
    ]
    .into_iter()
    .filter(|p| !text.contains(&format!("path = \"{p}\"")))
    .collect();
    assert!(
        missing.is_empty(),
        "{} does not ban {missing:?}",
        file.display()
    );
}

/// The lines of `src` that declare a loader entry point as a bodiless foreign function
/// (`fn dlopen(…);`, in an `extern` block of any shape), or link to one by name.
fn own_dl_declarations(src: &str) -> Vec<usize> {
    let line_of = |at: usize| src[..at].matches('\n').count() + 1;
    let mut found = Vec::new();
    let bytes = src.as_bytes();
    let mut at = 0;
    while let Some(i) = src[at..].find("fn").map(|i| at + i) {
        at = i + 2;
        let word_start = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
        let rest = &src[i + 2..];
        let name = rest.trim_start();
        if !word_start || name.len() == rest.len() {
            continue;
        }
        let Some(after) = LOADER.into_iter().find_map(|f| name.strip_prefix(f)) else {
            continue;
        };
        if !after.trim_start().starts_with('(') {
            continue;
        }
        // bodiless: a `;` before any `{`
        let semi = after.find(';');
        let brace = after.find('{');
        if semi.is_some_and(|s| brace.is_none_or(|b| s < b)) {
            found.push(line_of(i));
        }
    }
    for (n, line) in src.lines().enumerate() {
        if line.contains("link_name") && line.contains("\"dl") {
            found.push(n + 1);
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn no_source_declares_its_own_dl_loader() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for root in [
        "src",
        "tests",
        "../devlib-macros/src",
        "../devlib-cuda/src",
        "../devlib-dpdk/src",
        "../devlib-ibverbs/src",
        "../devlib-ibverbs/tests",
    ] {
        rust_files(&dir.join(root), &mut files);
    }
    // `dl.rs` is the one caller; this file holds the scan's fixtures.
    let exempt = [dir.join("src/dl.rs"), dir.join("tests/dl_bans.rs")];
    let mut found = Vec::new();
    for f in files.iter().filter(|f| !exempt.contains(f)) {
        let src = std::fs::read_to_string(f).expect("a source file");
        for line in own_dl_declarations(&src) {
            found.push(format!("{}:{line}", f.display()));
        }
    }
    assert!(
        found.is_empty(),
        "declares a dl loader itself (only devlib's `dl` module opens a library): {found:?}"
    );
}

/// The scan's required-to-fail fixtures, one per shape, and a body that is not a declaration.
#[test]
fn the_scan_sees_every_shape() {
    let block = "unsafe extern \"C\" {\n    fn dlopen(f: *const i8, m: i32) -> *mut u8;\n}\n";
    assert_eq!(own_dl_declarations(block), [2]);
    let one_line = "unsafe extern \"C\" { fn dlsym(h: *mut u8, s: *const i8) -> *mut u8; }\n";
    assert_eq!(own_dl_declarations(one_line), [1]);
    let next_line = "unsafe extern \"C\"\n{\n    fn dlvsym(h: *mut u8, s: *const i8, v: *const i8) -> *mut u8;\n}\n";
    assert_eq!(own_dl_declarations(next_line), [3]);
    let linked = "#[link(name = \"dl\")] unsafe extern \"C\" {\n    fn dlmopen(l: i64, f: *const i8, m: i32) -> *mut u8;\n}\n";
    assert_eq!(own_dl_declarations(linked), [2]);
    let closed = "unsafe extern \"C\" { fn dlclose(h: *mut u8) -> i32; }\n";
    assert_eq!(own_dl_declarations(closed), [1]);
    let renamed = "extern \"C\" {\n    #[link_name = \"dlsym\"]\n    fn find(h: *mut u8, s: *const i8) -> *mut u8;\n}\n";
    assert_eq!(own_dl_declarations(renamed), [2]);
    let defined = "fn dlopen_all(n: usize) -> usize {\n    n\n}\nfn dlsym(x: u8) -> u8 { x }\n";
    assert_eq!(own_dl_declarations(defined), Vec::<usize>::new());
}
