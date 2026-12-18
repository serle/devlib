//! The placing lock across a fork: a child forked while another thread of its parent holds
//! the lock is refused `Forked` at its import, where a mutex would wait for ever.

use std::sync::mpsc;
use std::thread;

use devlib::handover::{Refused, give_up};
use worldports::{MemfdFlags, Os, World};
use worldports_host::Host;

#[test]
#[cfg_attr(miri, ignore = "forks")]
fn a_child_forked_while_another_thread_holds_the_lock_is_refused_forked() {
    // The fork is made in a process of its own: one test, its helper thread and libtest's.
    if !devlib::test_util::alone(
        "a_child_forked_while_another_thread_holds_the_lock_is_refused_forked",
    ) {
        return;
    }
    let (held_tx, held_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let holder = thread::spawn(move || {
        let file = Host
            .os()
            .memfd_create(c"held", MemfdFlags::CLOEXEC)
            .expect("a memfd");
        let given = give_up(&Host, file).map_err(|(_, e)| e).expect("given up");
        held_tx.send(()).expect("the test waits");
        done_rx.recv().expect("the test answers");
        given.succeeded(&Host);
    });
    held_rx.recv().expect("the holder holds the lock");
    let file = Host
        .os()
        .memfd_create(c"child", MemfdFlags::CLOEXEC)
        .expect("a memfd");

    // SAFETY: the child calls only `give_up` (getpid, and no lock: it is refused before any
    // other call) and leaves with `_exit`, running no destructor of the parent's.
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0, "fork");
    if pid == 0 {
        let code = match give_up(&Host, file) {
            Err((_, Refused::Forked)) => 0,
            _ => 1,
        };
        // SAFETY: the child ends here, without unwinding into the harness.
        unsafe { libc::_exit(code) };
    }
    let mut status = 0;
    // SAFETY: `pid` is this process's child.
    assert_eq!(unsafe { libc::waitpid(pid, &raw mut status, 0) }, pid);
    assert!(
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
        "the child's import was refused Forked"
    );
    done_tx.send(()).expect("the holder waits");
    holder.join().expect("the holder");
    // The parent's lock was released by its holder, and is taken again here.
    let again = Host
        .os()
        .memfd_create(c"again", MemfdFlags::CLOEXEC)
        .expect("a memfd");
    let given = give_up(&Host, again)
        .map_err(|(_, e)| e)
        .expect("given up again");
    given.succeeded(&Host);
}
