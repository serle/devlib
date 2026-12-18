//! The path a frame takes over a real socket and real timelines, to a compositor of the test's
//! own: what it allocates, what wakes a sleeper, and what is told at the end.

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::Duration;

use common::rig::{PICTURE, Rig, image, memory, soon, window, world};
use devlib::test_util::{Watch, absent};
use devlib_wayland::wire::{ObjectId, wl_display};
use devlib_wayland::{
    Compositor, CompositorSpec, Event, Frame, NotEnded, NotOffered, PollError, Refusal,
    RequestError,
};
use worldports::{Clock, World};

/// Counts this thread's allocations.
struct Counting;

thread_local! {
    static ALLOCATED: Cell<u32> = const { Cell::new(0) };
}

// SAFETY: every call is the system allocator's own; the count touches a `Cell` with no
// destructor, which allocates nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATED.with(|n| n.set(n.get() + 1));
        // SAFETY: the caller's promise is the system allocator's.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        // SAFETY: as above.
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

#[test]
fn a_frame_and_its_release_allocate_nothing_and_make_four_calls() {
    let Some(rig) = Rig::start() else {
        return absent("a render node");
    };
    let watch = Watch::families(&["net", "os"]);
    // The observer allocates, so the count is taken over the host itself.
    let w = worldports_host::parts! { env: common::rig::Named(Some(rig.socket.clone())) };
    let comp = rig.connect(&w);
    let (window, images) = (window(&w, &comp), [image(&w, &comp), image(&w, &comp)]);
    let mut counted = 0;
    for turn in 1..=40 {
        let image = &images[turn % 2];
        let before = ALLOCATED.get();
        window.show(image, Frame::ready()).expect("free");
        counted += ALLOCATED.get() - before;
        assert!(!image.is_free());
        let frame = rig.frame(turn);
        rig.served().release(frame);
        rig.served().peer.present(frame, 1_000_000);
        let before = ALLOCATED.get();
        let (mut released, mut shown) = (false, false);
        while !(released && shown) {
            match comp.poll().expect("it lives") {
                Some(Event::Released { .. }) => released = true,
                Some(Event::Presented { at, .. }) => {
                    assert_eq!(at, None, "from before the world's first reading");
                    shown = true;
                }
                _ => {}
            }
        }
        counted += ALLOCATED.get() - before;
        assert!(image.is_free());
        if turn == 4 {
            counted = 0;
        }
    }
    assert_eq!(counted, 0);

    let w = world(&watch, Some(rig.socket.clone()));
    drop((window, images, comp));
    let comp = rig.connect(&w);
    let (window, image) = (common::rig::window(&w, &comp), image(&w, &comp));
    watch.reset();
    window.show(&image, Frame::ready()).expect("free");
    let calls: Vec<_> = watch.order().into_iter().map(|(entry, _)| entry).collect();
    assert_eq!(calls, ["os.syncobj_signal", "net.send"]);
    watch.reset();
    comp.look().expect("it lives");
    let calls: Vec<_> = watch.order().into_iter().map(|(entry, _)| entry).collect();
    assert_eq!(calls, ["net.unix_stream_recv_fds", "os.syncobj_query"]);
}

#[test]
fn a_release_wakes_a_sleeper_though_no_message_comes() {
    let Some(rig) = Rig::start() else {
        return absent("a render node");
    };
    let watch = Watch::families(&["os"]);
    let w = world(&watch, Some(rig.socket.clone()));
    let comp = rig.connect(&w);
    let (window, image) = (window(&w, &comp), image(&w, &comp));
    let frame = window.show(&image, Frame::ready()).expect("free");
    let seen = rig.frame(1);
    // Sleeping many times arms the point once.
    for _ in 0..5 {
        let early = w.clock().now() + Duration::from_millis(1);
        assert_eq!(comp.poll_by(early).expect("it lives"), None);
    }
    assert_eq!(watch.of("os.syncobj_eventfd").entered, 1);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(20));
            rig.served().release(seen);
        });
        let event = comp.poll_by(soon(&w)).expect("it lives");
        let released = Event::Released {
            surface: window.id(),
            image: image.id(),
            frame,
        };
        assert_eq!(event, Some(released));
    });
    assert_eq!(window.take_released(), Some((image.id(), frame)));
}

#[test]
fn a_release_just_before_the_end_is_told_before_it() {
    let Some(rig) = Rig::start() else {
        return absent("a render node");
    };
    let w = world(&Watch::families(&["os"]), Some(rig.socket.clone()));
    let comp = rig.connect(&w);
    let (window, image) = (window(&w, &comp), image(&w, &comp));
    window.show(&image, Frame::ready()).expect("free");
    let frame = rig.frame(1);
    {
        let mut served = rig.served();
        served.release(frame);
        served.hang_up = true;
    }
    let event = comp.poll_by(soon(&w)).expect("the release first");
    assert!(matches!(event, Some(Event::Released { .. })), "{event:?}");
    for _ in 0..3 {
        assert!(matches!(comp.poll_by(soon(&w)), Err(PollError::Closed)));
        assert!(matches!(comp.poll(), Err(PollError::Closed)));
    }
    let refused = window.show(&image, Frame::ready());
    assert!(matches!(refused, Err(RequestError::Broken)), "{refused:?}");
    assert!(comp.formats().modifiers(PICTURE.format).next().is_some());
}

#[test]
fn an_image_taken_in_the_look_that_ends_the_connection_is_free() {
    let Some(rig) = Rig::start() else {
        return absent("a render node");
    };
    let w = world(&Watch::families(&["os"]), Some(rig.socket.clone()));
    let comp = rig.connect(&w);
    rig.served().peer.hold_images = true;
    let image = std::thread::scope(|scope| {
        scope.spawn(|| {
            rig.until(|served| {
                let create = |request: &String| request == "zwp_linux_buffer_params_v1.create";
                served.peer.requests.iter().any(create).then(|| {
                    served.peer.answer_images();
                    let error = wl_display::Event::error {
                        object_id: ObjectId::DISPLAY,
                        code: 3,
                        message: "out of teeth".into(),
                    };
                    served.peer.tell(1, &error);
                })
            });
        });
        image(&w, &comp)
    });
    assert!(image.is_free());
    assert!(matches!(
        comp.poll_by(soon(&w)),
        Err(PollError::Protocol { .. })
    ));
    image.destroy().expect("the compositor does not have it");
}

#[test]
fn an_image_dropped_on_another_thread_ends_here_after_its_release() {
    let Some(rig) = Rig::start() else {
        return absent("a render node");
    };
    let w = world(&Watch::families(&["os"]), Some(rig.socket.clone()));
    let comp = rig.connect(&w);
    let (window, image) = (window(&w, &comp), image(&w, &comp));
    window.show(&image, Frame::ready()).expect("free");
    let image = image.destroy().expect_err("the compositor has it");
    assert_eq!(*image.error(), NotEnded::StillHeld);
    let image = image.into_owner();
    std::thread::scope(|scope| {
        scope.spawn(move || drop(image));
    });
    let ended = |served: &common::rig::Served| {
        let destroyed = |request: &String| request == "wl_buffer.destroy";
        served.peer.requests.iter().any(destroyed)
    };
    comp.look().expect("it lives");
    let frame = rig.frame(1);
    assert!(!ended(&rig.served()), "still on screen");
    rig.served().release(frame);
    let id = window.id();
    window.close();
    let mut events = Vec::new();
    while events.last() != Some(&Event::Closed { surface: id }) {
        events.extend(comp.poll_by(soon(&w)).expect("it lives"));
    }
    rig.until(|served| ended(served).then_some(()));
    assert!(rig.served().peer.windows.is_empty());
    comp.close().expect("nothing counts it");
}

#[test]
fn a_connection_ends_only_when_nothing_counts_it() {
    let Some(rig) = Rig::start() else {
        return absent("a render node");
    };
    let w = world(&Watch::families(&["os"]), Some(rig.socket.clone()));
    let comp = rig.connect(&w);
    let image = image(&w, &comp);
    let comp = comp.close().expect_err("the image counts it");
    assert_eq!(*comp.error(), NotEnded::Shared);
    let second = Rig::start().expect("as the first");
    let there = world(&Watch::families(&["os"]), Some(second.socket.clone()));
    let other = second.connect(&there);
    let window = window(&there, &other);
    let refused = window.show(&image, Frame::ready());
    assert!(matches!(refused, Err(RequestError::OtherConnection)));
    drop(image);
    comp.into_owner().close().expect("the last");
}

#[test]
fn a_compositor_that_does_not_read_is_never_waited_for() {
    let Some(rig) = Rig::start() else {
        return absent("a render node");
    };
    let w = world(&Watch::families(&["os"]), Some(rig.socket.clone()));
    let comp = rig.connect(&w);
    let window = window(&w, &comp);
    rig.served().reading = false;
    let title = "x".repeat(1024);
    let refused = loop {
        if let Err(refused) = window.set_title(&title) {
            break refused;
        }
    };
    assert!(matches!(refused, RequestError::Full));
    // A constructor that waits gives up at its deadline, and leaves nothing.
    let early = w.clock().now() + Duration::from_millis(2);
    // SAFETY: the rig's compositor reads no image's memory, and nothing writes it.
    let late = unsafe { comp.import_by(&memory(&w), PICTURE, early) };
    assert!(late.expect("no refusal").is_none());
    window.close();
    rig.served().reading = true;
    let mut room = false;
    while !room {
        room = comp.poll_by(soon(&w)).expect("it lives") == Some(Event::Room);
    }
    rig.until(|served| served.peer.windows.is_empty().then_some(()));
}

#[test]
fn what_is_not_there_is_refused_by_name_or_waited_for() {
    let w = world(&Watch::families(&["os"]), None);
    let refused = Compositor::connect_by(&w, CompositorSpec::default(), soon(&w));
    let refused = refused.map(drop).expect_err("the environment is empty");
    assert!(matches!(refused.error(), Refusal::NoAddress));
    assert_eq!(devlib_wayland::status(&w), None);

    let nobody = std::env::temp_dir().join("wayland-nobody-listens");
    let w = world(&Watch::families(&["os"]), Some(nobody.clone()));
    assert_eq!(devlib_wayland::status(&w), Some(nobody));
    let early = w.clock().now() + Duration::from_millis(30);
    let late = Compositor::connect_by(&w, CompositorSpec::default(), early);
    assert!(late.expect("not there yet").is_none());
    assert!(w.clock().now() >= early);

    let Some(rig) = Rig::start() else {
        return absent("a render node");
    };
    let w = world(&Watch::families(&["os"]), Some(rig.socket.clone()));
    rig.served().peer.absent = Some("wp_linux_drm_syncobj_manager_v1");
    let refused = Compositor::connect_by(&w, rig.spec(), soon(&w));
    let refused = refused.map(drop).expect_err("no explicit sync");
    assert!(matches!(
        refused.error(),
        Refusal::NotOffered(NotOffered {
            what: "wp_linux_drm_syncobj_manager_v1",
            needs: 1,
            offered: None
        })
    ));
    assert_eq!(refused.into_spec(), rig.spec());
}
