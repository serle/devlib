//! A test that forks runs in a process of its own: [`alone`].

use std::process::Command;
use std::{env, fs};

/// The variable that names the one test a re-run process runs.
const ALONE: &str = "DEVLIB_ALONE";

/// Whether this process is the one that runs `test` by itself; if not, runs it so and
/// answers `false`.
///
/// A child forked from a process with other threads may find a lock (the allocator's, a
/// driver's) held by a thread that does not exist in it, and deadlock on its first use. So a
/// test that forks re-runs its own binary with only `test` selected and one test thread
/// (`--exact <test> --test-threads 1`), and forks there; this process waits for that one and
/// takes its outcome. In the re-run, `alone` answers `true` and the test goes on.
///
/// # Panics
///
/// Where the re-run cannot start, or fails.
#[must_use]
pub fn alone(test: &str) -> bool {
    if env::var_os(ALONE).is_some_and(|named| named == test) {
        return true;
    }
    let status = Command::new(env::current_exe().expect("this test binary"))
        .args(["--exact", test, "--nocapture", "--test-threads", "1"])
        .env(ALONE, test)
        .status()
        .expect("the re-run starts");
    assert!(status.success(), "{test}, run alone: {status}");
    false
}

/// How many threads this process has (`/proc/self/task`): 0 where it cannot be read.
#[must_use]
pub fn threads() -> usize {
    fs::read_dir("/proc/self/task").map_or(0, Iterator::count)
}
