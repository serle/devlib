//! A forked child shares its parent's socket, so a byte from it would land in the middle of the
//! parent's messages: every call of the child's is refused, dropping what it inherited sends
//! nothing, and the parent goes on.

mod common;

use common::rig::{PICTURE, Rig, SIZE, image, memory, window, world};
use devlib::test_util::{Watch, absent, alone};
use devlib_wayland::{
    Event, Frame, NotEnded, PollError, Refusal, RequestError, Window, WindowSpec,
};

#[test]
fn a_forked_child_sends_nothing_over_its_parents_connection() {
    if !alone("a_forked_child_sends_nothing_over_its_parents_connection") {
        return;
    }
    let Some(rig) = Rig::start() else {
        return absent("a render node");
    };
    let watch = Watch::families(&["net", "os"]);
    let w = world(&watch, Some(rig.socket.clone()));
    let comp = rig.connect(&w);
    let (window, image) = (window(&w, &comp), image(&w, &comp));
    let picture = memory(&w);
    watch.reset();

    // SAFETY: the child makes refused calls only, and leaves with `_exit`; glibc's fork leaves
    // the allocator's locks free in it, and it takes none of the rig's.
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0, "fork");
    if pid == 0 {
        let mut code = 0;
        if !matches!(
            window.show(&image, Frame::ready()),
            Err(RequestError::Forked)
        ) {
            code |= 1;
        }
        if !matches!(comp.poll(), Err(PollError::Forked)) {
            code |= 2;
        }
        // SAFETY: refused before anything is sent.
        let made = unsafe { comp.import(&picture, PICTURE) };
        if !matches!(made, Err(e) if matches!(e.error(), Refusal::Forked)) {
            code |= 4;
        }
        let made = Window::open(&comp, WindowSpec::new("grid", "t", SIZE));
        if !matches!(made, Err(e) if matches!(e.error(), Refusal::Forked)) {
            code |= 8;
        }
        if !matches!(image.destroy(), Err(e) if *e.error() == NotEnded::Forked) {
            code |= 16;
        }
        drop((window, comp));
        let sent = ["net.send", "net.unix_stream_send_fds", "os.syncobj_signal"];
        if sent.iter().any(|entry| watch.of(entry).entered != 0) {
            code |= 32;
        }
        // SAFETY: the child ends here, without unwinding into the harness.
        unsafe { libc::_exit(code) };
    }
    let mut status = 0;
    // SAFETY: `pid` is this process's child.
    assert_eq!(unsafe { libc::waitpid(pid, &raw mut status, 0) }, pid);
    assert!(libc::WIFEXITED(status), "the child exited");
    assert_eq!(
        libc::WEXITSTATUS(status),
        0,
        "bits: 1 show, 2 poll, 4 import, 8 open, 16 destroy, 32 something was sent"
    );
    window
        .show(&image, Frame::ready())
        .expect("the parent's still works");
    let frame = rig.frame(1);
    rig.served().release(frame);
    while !matches!(comp.poll().expect("it lives"), Some(Event::Released { .. })) {}
}
