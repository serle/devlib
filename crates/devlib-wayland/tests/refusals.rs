//! Each of the world's calls on the way refused in turn: the answer is typed and names the
//! call, nothing is left behind, and the next call works.

mod common;

use common::rig::{PICTURE, Rig, SIZE, image, memory, soon, window, world};
use devlib::test_util::{Seen, Watch, absent};
use devlib_wayland::{Compositor, Frame, PollError, Refusal, RequestError, Window, WindowSpec};

/// The call a refusal names.
fn named(refusal: &Refusal) -> &'static str {
    match refusal {
        Refusal::World(error) | Refusal::Ended(PollError::World(error)) => error.call(),
        other => panic!("{other}"),
    }
}

#[test]
fn a_refused_connect_leaves_nothing_and_the_next_works() {
    let Some(rig) = Rig::start() else {
        return absent("a render node");
    };
    let watch = Watch::families(&["net", "os", "fs"]);
    let w = world(&watch, Some(rig.socket.clone()));
    for (entry, code) in [
        ("net.unix_stream_connect", "EACCES"),
        ("net.unix_stream_recv_fds", "ENOMEM"),
        ("net.send", "ENOBUFS"),
        ("fs.fstat", "ENOMEM"),
        ("os.mmap_file", "ENOMEM"),
        ("os.eventfd", "EMFILE"),
        ("os.poll_by", "ENOMEM"),
    ] {
        watch.reset();
        watch.refuse_next(entry, code);
        let refused = Compositor::connect_by(&w, rig.spec(), soon(&w));
        let refused = refused.map(drop).expect_err(entry);
        assert_eq!(named(refused.error()), entry);
        assert_eq!(watch.refused(), 1, "{entry}");
        rig.connect(&w).close().expect("nothing is left");
    }
}

#[test]
fn a_refused_call_of_a_live_connection_is_typed_and_the_next_works() {
    let Some(rig) = Rig::start() else {
        return absent("a render node");
    };
    let watch = Watch::families(&["net", "os"]);
    let w = world(&watch, Some(rig.socket.clone()));
    let comp = rig.connect(&w);
    let made = [
        ("os.syncobj_create", "ENOMEM"),
        ("os.syncobj_export", "EMFILE"),
        ("net.unix_stream_send_fds", "ENOBUFS"),
    ];
    for (entry, code) in [("os.dup_cloexec", "EMFILE")].iter().chain(&made) {
        watch.reset();
        watch.refuse_next(entry, code);
        // SAFETY: the rig's compositor reads no image's memory, and nothing writes it.
        let refused = unsafe { comp.import(&memory(&w), PICTURE) };
        let refused = refused.map(drop).expect_err(entry);
        assert_eq!((named(refused.error()), watch.refused()), (*entry, 1));
        assert_eq!(refused.into_spec(), PICTURE);
        drop(image(&w, &comp));
    }
    for (entry, code) in made {
        watch.reset();
        watch.refuse_next(entry, code);
        let refused = Window::open(&comp, WindowSpec::new("grid", "t", SIZE));
        let refused = refused.map(drop).expect_err(entry);
        assert_eq!((named(refused.error()), watch.refused()), (entry, 1));
        drop(window(&w, &comp));
    }

    let (window, image) = (window(&w, &comp), image(&w, &comp));
    watch.reset();
    watch.refuse_next("os.syncobj_signal", "EINVAL");
    let refused = window.show(&image, Frame::ready());
    assert!(
        matches!(&refused, Err(RequestError::World(e)) if e.call() == "os.syncobj_signal"),
        "{refused:?}"
    );
    assert_eq!(watch.of("net.send"), Seen::default(), "nothing was sent");
    assert!(image.is_free());
    // The send itself: the frame is written, and goes with the next call.
    watch.refuse_next("net.send", "ENOBUFS");
    let refused = window.show(&image, Frame::ready());
    assert!(matches!(&refused, Err(RequestError::World(e)) if e.call() == "net.send"));
    assert!(!image.is_free());
    comp.look().expect("it goes now");
    let frame = rig.frame(1);

    // The windows closed above are told of, and nothing else is left to tell.
    while comp.poll().expect("it lives").is_some() {}
    for (entry, code) in [
        ("net.unix_stream_recv_fds", "ENOMEM"),
        ("os.syncobj_query", "EINVAL"),
        ("os.syncobj_eventfd", "ENOMEM"),
        ("os.poll_by", "ENOMEM"),
    ] {
        watch.refuse_next(entry, code);
        let refused = comp.poll_by(soon(&w));
        assert!(
            matches!(&refused, Err(PollError::World(e)) if e.call() == entry),
            "{entry}: {refused:?}"
        );
        comp.look().expect("the next works");
    }
    rig.served().release(frame);
    while !image.is_free() {
        comp.poll_by(soon(&w)).expect("it lives");
    }
}
