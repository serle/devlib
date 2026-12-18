//! What the integration tests need beyond the declarations: where the fixtures are, a third
//! party's own load of a library, and a test run in a process of its own.
//!
//! Each call that reaches the loader takes the world the test runs in (`&Host`, for a real load).

use core::ffi::{CStr, c_void};
use core::ptr::NonNull;
use core::sync::atomic::AtomicBool;
use std::ffi::CString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use worldports::{Clock, Timestamp, World, WorldCell};

use crate::dl::{self, Scope};

/// Resolves `entries` against `L`'s binding in `w` as a table's expansion does, over slices,
/// and sets `resolved` in `w` on success; the addresses as raw pointers, for the tests' own
/// checks.
///
/// # Errors
///
/// As `__private::resolve`.
pub fn resolve<L: crate::Library>(
    w: &impl World,
    rows: &'static [crate::Requirement],
    at: Option<crate::Version>,
    entries: &[(&'static str, &[&'static str])],
    resolved: &'static WorldCell<AtomicBool>,
) -> Result<Vec<*const c_void>, crate::LoadError> {
    let mut addrs = vec![None::<NonNull<c_void>>; entries.len()];
    let since = vec![at; entries.len()];
    let required = vec![true; entries.len()];
    // SAFETY: no device: the entries resolve against the binding.
    unsafe {
        crate::table::resolve_into::<L, _>(w, None, rows, &since, entries, &required, &mut addrs)
    }?;
    crate::rows::set_resolved(w, resolved);
    // Every entry was required, so each is there.
    Ok(addrs
        .iter()
        .flatten()
        .map(|a| a.as_ptr().cast_const())
        .collect())
}

/// A deadline on `w`'s clock far enough for another test thread's bind of the same library
/// to end: what a test gives `open_by` and `resolve_by`.
#[must_use]
pub fn soon(w: &impl World) -> Timestamp {
    w.clock().now() + Duration::from_secs(30)
}

/// A looked-up address as a table entry.
///
/// # Panics
///
/// When `addr` is null, which no resolved address is.
///
/// # Safety
///
/// `addr` is the address of a function of `F`'s signature.
#[must_use]
pub unsafe fn entry<F: crate::table::Entry>(addr: *const c_void) -> F {
    let addr = NonNull::new(addr.cast_mut()).expect("a resolved address");
    // SAFETY: this function's contract.
    unsafe { F::from_addr(addr) }
}

/// The variable that marks a test process as the isolated run of one test.
const ISOLATED: &str = "DEVLIB_ISOLATED";

/// The directory `build.rs` built the fixture libraries into.
#[must_use]
pub fn dir() -> &'static Path {
    Path::new(env!("DEVLIB_FIXTURES"))
}

/// A fixture library's path, by file name.
///
/// # Panics
///
/// When the path holds a NUL byte, which a built path never does.
#[must_use]
pub fn path(file: &str) -> CString {
    let path = dir().join(file);
    CString::new(path.into_os_string().into_encoded_bytes()).expect("a path without NUL")
}

/// Loads a library as a third party in the process would, by name or path: `RTLD_GLOBAL`
/// joins its symbols to the global scope, `RTLD_LOCAL` keeps them to itself. Whether it
/// loaded.
#[must_use]
pub fn load(w: &impl World, name: &CStr, global: bool) -> bool {
    if global {
        dl::open_global(w.loader(), name).is_ok()
    } else {
        dl::open(w.loader(), name).is_ok()
    }
}

/// A symbol from a library a third party loaded: the handle `dlopen(NOLOAD)` gives for
/// `library`, then `dlsym` through it.
#[must_use]
pub fn symbol_in(w: &impl World, library: &CStr, name: &CStr) -> Option<*const c_void> {
    let h = dl::mapped(w.loader(), library)?;
    dl::sym(w.loader(), Scope::In(h), name).map(|p| p.as_ptr().cast_const())
}

/// Whether `library` is in the process's link map: `dlopen(RTLD_NOLOAD)` finds it.
#[must_use]
pub fn mapped(w: &impl World, library: &CStr) -> bool {
    dl::mapped(w.loader(), library).is_some()
}

/// `dlvsym(RTLD_DEFAULT, name, node)`: whether the process's global scope offers `name` at
/// `node`.
#[must_use]
pub fn global_at_node(w: &impl World, name: &CStr, node: &CStr) -> bool {
    dl::vsym(w.loader(), Scope::Process, name, node).is_some()
}

/// `dlsym(RTLD_DEFAULT, name)`: whether the process's global scope offers `name`.
#[must_use]
pub fn global(w: &impl World, name: &CStr) -> bool {
    dl::sym(w.loader(), Scope::Process, name).is_some()
}

/// `dlsym` through the main program's handle, which searches the global scope.
#[must_use]
pub fn via_main_program(w: &impl World, name: &CStr) -> Option<*const c_void> {
    dl::sym(w.loader(), Scope::In(dl::main_program(w.loader())), name)
        .map(|p| p.as_ptr().cast_const())
}

/// The file of the object holding `addr`, as the loader recorded it.
#[must_use]
pub fn file_at(w: &impl World, addr: *const c_void) -> Option<PathBuf> {
    dl::file_at(w.loader(), NonNull::new(addr.cast_mut())?)
}

/// Whether `addr` lies in the executable, by link-map entry.
#[must_use]
pub fn in_executable(w: &impl World, addr: *const c_void) -> bool {
    NonNull::new(addr.cast_mut()).is_some_and(|a| dl::in_executable(w.loader(), a))
}

/// The exported symbol at `addr`, as `dladdr` names it (`cuCtxCreate_v3`).
#[must_use]
pub fn symbol_at(w: &impl World, addr: *const c_void) -> Option<String> {
    dl::symbol_at(w.loader(), NonNull::new(addr.cast_mut())?)
}

/// Runs the top-level test `test` of the calling binary in a process of its own.
///
/// The bindings it makes and the libraries it loads touch no other test; `env` is added to
/// its environment. Returns `true` in that process, where the test's body runs, and `false`
/// in the caller, once the isolated run passed.
///
/// # Panics
///
/// In the caller, when the isolated run fails or does not run the test.
#[must_use]
pub fn isolated(test: &str, env: &[(&str, &str)]) -> bool {
    if std::env::var(ISOLATED).as_deref() == Ok(test) {
        return true;
    }
    let exe = std::env::current_exe().expect("the test binary's path");
    // The fixtures' folder joins the loader's search path: the test binary's RUNPATH finds a
    // fixture opened alone, and not the members of a set, so without this
    // the set tests pass only where cargo's own environment names the folder.
    let mut search = std::ffi::OsString::from(dir());
    if let Some(path) = std::env::var_os("LD_LIBRARY_PATH").filter(|path| !path.is_empty()) {
        search.push(":");
        search.push(path);
    }
    let out = Command::new(exe)
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env("LD_LIBRARY_PATH", search)
        .env(ISOLATED, test)
        .envs(env.iter().copied())
        .output()
        .expect("the test binary runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "the isolated run of {test} failed ({}):\n{stdout}\n{stderr}",
        out.status
    );
    // A test that skipped (its library absent on this host) says so in the caller's output.
    for line in stderr.lines().filter(|l| l.starts_with("skipped:")) {
        let _ = writeln!(std::io::stderr(), "{test}: {line}");
    }
    false
}
