//! Memory one process writes while another reads it: the second process, and what it must see.

use std::env;
use std::io::stdin;
use std::os::fd::{AsFd, OwnedFd};
use std::process::{Command, Stdio};

const FACTS: &str = "DEVLIB_WATCHED";

/// Runs the test `watcher` of this binary in another process, which is given `fd` and `facts`,
/// and calls `write` with 1, 2, 3 and so on until it ends.
///
/// # Panics
///
/// If the other process does not start, or fails.
pub fn watched_by(watcher: &str, fd: OwnedFd, facts: &str, mut write: impl FnMut(u32)) {
    let mut child = Command::new(env::current_exe().expect("this test binary"))
        .args(["--exact", watcher, "--nocapture", "--test-threads", "1"])
        .env(FACTS, facts)
        .stdin(Stdio::from(fd))
        .spawn()
        .expect("the other process starts");
    for picture in 1.. {
        write(picture);
        if let Some(status) = child.try_wait().expect("a child") {
            assert!(status.success(), "{watcher}, in its process: {status}");
            return;
        }
    }
}

/// What [`watched_by`] gave this process; `None` where the test was not started by it, and has
/// nothing to do.
///
/// # Panics
///
/// If the descriptor cannot be duplicated.
#[must_use]
pub fn watching() -> Option<(OwnedFd, String)> {
    let facts = env::var(FACTS).ok()?;
    let fd = stdin().as_fd().try_clone_to_owned();
    Some((fd.expect("the descriptor given"), facts))
}

/// Pictures of memory whose writer fills every word with 1, then with 2, and so on.
#[derive(Debug, Default)]
pub struct Pictures {
    last: Vec<u32>,
    /// How many differed from the one before.
    pub fresh: usize,
    /// How many held words of more than one filling.
    pub torn: usize,
}

impl Pictures {
    /// Takes the next picture: no word may be older than it was in the last one.
    ///
    /// # Panics
    ///
    /// If one is, or there are none.
    pub fn look(&mut self, words: &[u32]) {
        self.last.resize(words.len(), 0);
        let back = words
            .iter()
            .zip(&self.last)
            .position(|(new, old)| new < old);
        assert_eq!(back, None, "a word that went back");
        assert!(!words.is_empty(), "a picture of something");
        self.fresh += usize::from(words != self.last);
        self.torn += usize::from(words.iter().any(|word| *word != words[0]));
        self.last.copy_from_slice(words);
    }

    /// Whether the writer was seen at work often enough.
    #[must_use]
    pub fn enough(&self) -> bool {
        self.fresh >= 100
    }
}
