//! The fork rule on a real fork: a counted object dropped in a forked child makes no undo, and
//! its explicit end there is refused `Forked`; the parent's own drop then undoes it, once.

use std::fs::File;
use std::io::Read;
use std::os::fd::{FromRawFd, OwnedFd};

use devlib::{Counted, EndRefusal, Undo, Undone};
use worldports_host::Host;

/// An object whose undo writes one byte to a pipe.
struct Object {
    pipe: i32,
}

impl Undo for Object {
    const WHAT: &str = "test object";
    type World = Host;
    fn world(&self) -> &Host {
        &Host
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the pipe's write end is open for the life of the test, and one byte is
        // valid for the read.
        let wrote = unsafe { libc::write(self.pipe, c"u".as_ptr().cast(), 1) };
        assert_eq!(wrote, 1);
        Undone::Done
    }
}

#[test]
#[cfg_attr(miri, ignore = "forks")]
fn a_forked_child_neither_ends_nor_drops_the_parents_object() {
    // The fork is made in a process of its own: one test, and its thread and libtest's.
    if !devlib::test_util::alone("a_forked_child_neither_ends_nor_drops_the_parents_object") {
        return;
    }
    let threads = devlib::test_util::threads();
    assert!(
        threads <= 2,
        "the harness's thread and this test's: {threads}"
    );
    let mut ends = [0; 2];
    // SAFETY: `ends` is valid for the two descriptors.
    let piped = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) };
    assert_eq!(piped, 0);
    let [read_end, write_end] = ends;
    let first = Counted::new(Object { pipe: write_end });
    let second = Counted::new(Object { pipe: write_end });

    // SAFETY: the child calls only what the fork rule makes it call (getpid, pidfd_open,
    // statx, close) and leaves with `_exit`, running no destructor of the parent's.
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0, "fork");
    if pid == 0 {
        drop(first);
        let refused = match second.end(|_| Ok::<(), ()>(())) {
            Err((kept, EndRefusal::Forked)) => {
                drop(kept);
                0
            }
            _ => 1,
        };
        // SAFETY: the child ends here, without unwinding into the harness.
        unsafe { libc::_exit(refused) };
    }
    let mut status = 0;
    // SAFETY: `pid` is this process's child.
    assert_eq!(unsafe { libc::waitpid(pid, &raw mut status, 0) }, pid);
    assert!(
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
        "the child's end was refused Forked"
    );

    drop(first);
    drop(second);
    // SAFETY: the write end is this test's, and closed once.
    unsafe { libc::close(write_end) };
    // SAFETY: the read end is this test's, owned from here.
    let mut read = File::from(unsafe { OwnedFd::from_raw_fd(read_end) });
    let mut undone = Vec::new();
    read.read_to_end(&mut undone).expect("read the pipe");
    assert_eq!(
        undone, b"uu",
        "two undos, both the parent's: none in the child"
    );
}
