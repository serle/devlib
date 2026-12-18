//! The session alone, fed bytes: no socket, no clock, no thread.

#[path = "common/hands.rs"]
mod hands;
#[path = "common/pair.rs"]
mod pair;
#[path = "common/peer.rs"]
mod peer;

use devlib_wayland::wire::{
    Kind, ObjectId, Wire, wl_display, wl_registry, xdg_toplevel, xdg_wm_base,
};
use devlib_wayland::{
    Bar, Event, Fourcc, FrameSpec, ImageSpec, Limits, Mode, NotHeld, PollError, Rect, Refusal,
    RequestError, Seat, Size, States, Step, WindowSpec,
};
use pair::{Pair, SIZE, spec};
use peer::{DEVICE, MODIFIERS, REFRESH, SCANOUT_ONLY};

/// All of the picture, all of it new.
const PLAIN: FrameSpec<'static> = FrameSpec {
    part: None,
    changed: None,
    ask_draw: false,
};
const ASKING: FrameSpec<'static> = FrameSpec {
    ask_draw: true,
    ..PLAIN
};

/// A seeded sequence of numbers (xorshift).
fn numbers(mut seed: u64) -> impl FnMut() -> u64 {
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    }
}

#[test]
fn connecting_finds_the_globals_the_clock_and_the_formats() {
    let pair = Pair::whole().connected();
    assert_eq!(pair.session.clock(), Some(1));
    assert_eq!(pair.session.globals().len(), 10);
    let formats = pair.session.formats().expect("they came");
    assert_eq!(formats.device(), DEVICE);
    // The monitor's own choice first, without what the GPU cannot read, and each once.
    let modifiers: Vec<_> = formats.modifiers(Fourcc::XRGB8888).collect();
    assert_eq!(modifiers, MODIFIERS);
    assert!(!modifiers.contains(&SCANOUT_ONLY));
    assert_eq!(formats.modifiers(Fourcc::ABGR8888).count(), 0);
}

#[test]
fn a_missing_or_lower_global_is_refused_by_name() {
    for what in [
        "wl_compositor",
        "xdg_wm_base",
        "zwp_linux_dmabuf_v1",
        "wp_linux_drm_syncobj_manager_v1",
        "wp_presentation",
        "zxdg_decoration_manager_v1",
        "wp_viewporter",
        "wp_fractional_scale_manager_v1",
    ] {
        for lower in [false, true] {
            let mut pair = Pair::whole();
            *if lower {
                &mut pair.peer.lower
            } else {
                &mut pair.peer.absent
            } = Some(what);
            pair.talk().expect("the connection itself is sound");
            let refusal = pair.session.refusal().expect("refused");
            assert_eq!(refusal.what, what);
            assert_eq!(refusal.offered, lower.then(|| refusal.needs - 1));
            assert!(!pair.session.is_ready());
            assert!(pair.import(SIZE).is_err());
        }
    }
}

/// A whole conversation, answered as what was sent and what was told.
fn conversation(cut: impl FnMut() -> usize + 'static) -> (Vec<u8>, Vec<Event>) {
    let mut pair = Pair::new(cut).connected();
    let window = pair.window();
    let [one, two] = pair.images();
    let first = pair.show(window, one);
    pair.session
        .frame(window, two, ASKING)
        .expect("the other image")
        .commit();
    pair.talk().expect("two frames");
    let second = pair.peer.frames[1];
    pair.peer.skip(first);
    pair.peer.present(second, 5_000_000_042);
    pair.peer.draw_now(second);
    let shown = pair.peer.windows[0];
    pair.peer.configure(shown, (800, 500), &[4]);
    pair.peer.tell(1, &wl_display::Event::delete_id { id: 900 });
    let ping = xdg_wm_base::Event::ping { serial: 99 };
    let on = pair.peer.object(Kind::xdg_wm_base);
    pair.peer.tell(on, &ping);
    pair.talk().expect("it answers");
    pair.session.released(one).expect("held");
    pair.session.released(two).expect("held");
    pair.session.drop_image(one);
    pair.session.close(window);
    pair.talk().expect("it closes");
    pair.step().expect("it lives");
    assert!(pair.peer.windows.is_empty());
    (pair.sent, pair.told)
}

#[test]
fn however_the_bytes_are_cut_the_conversation_is_the_same() {
    // The order of events may differ: the marks on a window or an image are handed out before
    // the news, whatever came first.
    let conversation = |cut: Box<dyn FnMut() -> usize>| {
        let (sent, told) = conversation(cut);
        let mut told: Vec<_> = told.iter().map(|event| format!("{event:?}")).collect();
        told.sort_unstable();
        (sent, told)
    };
    let whole = conversation(Box::new(|| usize::MAX));
    assert_eq!(whole.1.len(), 10);
    for cut in 1..=9 {
        assert!(
            conversation(Box::new(move || cut)) == whole,
            "cut every {cut}"
        );
    }
    for seed in 1..=if cfg!(miri) { 2 } else { 40 } {
        let mut next = numbers(seed);
        let cut = move || 1 + usize::try_from(next() % 97).expect("small");
        assert!(conversation(Box::new(cut)) == whole, "seed {seed}");
    }
}

#[test]
fn what_is_told_of_a_frame() {
    let mut pair = Pair::whole().connected();
    let window = pair.window();
    assert_eq!(
        pair.told(),
        [Event::Resized {
            surface: window,
            size: SIZE,
            pixels: SIZE,
            states: States {
                tiled: true,
                ..States::default()
            },
            bar: Bar::Theirs,
        }]
    );
    let [image] = pair.images();
    assert_eq!(pair.told(), [Event::Imported { image }]);
    let frame = pair.show(window, image);
    assert_eq!((frame.acquire, frame.release, frame.damage), (1, 1, 1));
    assert!(
        frame.acknowledged.is_some(),
        "the size goes with its picture"
    );
    pair.peer.present(frame, 3_000_000_005);
    pair.talk().expect("it lives");
    let [
        Event::Presented {
            surface,
            at: None,
            at_raw: 3_000_000_005,
            refresh: Some(refresh),
            zero_copy: true,
            ..
        },
    ] = *pair.told()
    else {
        panic!("shown once");
    };
    assert_eq!((surface, refresh.subsec_nanos()), (window, REFRESH));

    // Held until the caller has seen both points raised.
    assert!(matches!(
        pair.session.frame(window, image, PLAIN).map(drop),
        Err(RequestError::StillHeld)
    ));
    let held = *pair.session.held().next().expect("one");
    assert_eq!((held.release, held.acquire), (1, 1));
    pair.session.released(image).expect("held");
    assert_eq!(pair.session.released(image), Err(NotHeld));
    assert_eq!(
        pair.session.take_released(window),
        Some((image, held.frame))
    );
    assert_eq!(pair.session.take_released(window), None);
    let again = pair.show(window, image);
    assert_eq!((again.acquire, again.release), (2, 2));
    assert_eq!(again.acknowledged, None, "said once");
}

#[test]
fn a_plain_frame_is_108_bytes_and_a_dropped_one_is_none() {
    let mut pair = Pair::whole().connected();
    let window = pair.window();
    let [one, two, three] = pair.images();
    pair.show(window, one);
    drop(pair.session.frame(window, two, ASKING).expect("ready"));
    assert!(pair.session.offer().is_none(), "nothing was written");
    let size = |pair: &mut Pair| pair.session.offer().expect("a frame").bytes.len();
    pair.session
        .frame(window, two, PLAIN)
        .expect("ready")
        .commit();
    assert_eq!(size(&mut pair), 108);
    pair.talk().expect("shown");
    let rect = |x| Rect {
        x,
        y: 0,
        width: 8,
        height: 8,
    };
    pair.session
        .frame(
            window,
            three,
            FrameSpec {
                changed: Some(&[rect(0), rect(16)]),
                ..ASKING
            },
        )
        .expect("ready")
        .commit();
    assert_eq!(size(&mut pair), 84 + 2 * 24 + 12);
    pair.talk().expect("shown");
    // Asked once, however often.
    pair.session.ask_draw(window).expect("asked already");
    assert!(pair.session.offer().is_none());
}

#[test]
fn a_closed_window_waits_for_its_last_picture() {
    let mut pair = Pair::whole().connected();
    let (window, other) = (pair.window(), pair.window());
    let [one, two] = pair.images();
    pair.show(window, one);
    pair.show(other, two);
    pair.told();
    pair.session.close(window);
    pair.session.close(window); // closing twice is closing once
    pair.talk().expect("it lives");
    assert!(!pair.session.is_closed(window));
    assert!(!pair.peer.windows[0].mapped);
    assert!(matches!(
        pair.session.frame(window, one, PLAIN).map(drop),
        Err(RequestError::Closed)
    ));
    pair.session.drop_image(one);
    pair.session.released(one).expect("held");
    pair.talk().expect("it lives");
    assert!(pair.session.is_closed(window));
    assert_eq!(pair.told(), [Event::Closed { surface: window }]);
    assert_eq!(pair.peer.windows.len(), 1);
    assert_eq!(pair.session.held().count(), 1, "the other goes on");
}

#[test]
fn an_image_may_be_refused_or_dropped_before_its_answer() {
    let mut pair = Pair::whole().connected();
    let window = pair.window();
    pair.told();
    pair.peer.refuse_image = true;
    let refused = pair.import(SIZE).expect("room");
    pair.talk().expect("it lives");
    assert_eq!(pair.told(), [Event::ImportRefused { image: refused }]);
    assert_eq!(pair.session.is_imported(refused), Some(false));
    assert!(matches!(
        pair.session.frame(window, refused, PLAIN).map(drop),
        Err(RequestError::NotImported)
    ));
    pair.session.drop_image(refused);

    pair.peer.hold_images = true;
    let dropped = pair.import(SIZE).expect("room");
    pair.talk().expect("it lives");
    assert_eq!(pair.session.is_imported(dropped), None);
    pair.session.drop_image(dropped);
    pair.peer.answer_images();
    pair.talk().expect("it lives");
    assert_eq!(pair.told(), []);
    let made = |name: &str| pair.peer.requests.iter().filter(|r| *r == name).count();
    assert_eq!(made("wl_buffer.destroy"), 1);
    assert_eq!(made("zwp_linux_buffer_params_v1.destroy"), 2);
    assert_eq!(made("wp_linux_drm_syncobj_timeline_v1.destroy"), 2);
}

#[test]
fn what_no_image_and_no_window_is_like_is_refused_before_anything_is_sent() {
    let mut pair = Pair::whole().connected();
    let refused = |pair: &mut Pair, spec: ImageSpec, fds: usize| {
        let fds = vec![2; fds].into_iter();
        let refusal = pair.session.import(&spec, fds, 3).expect_err("refused");
        assert!(pair.session.offer().is_none());
        refusal
    };
    let good = spec(SIZE);
    let zero = ImageSpec {
        size: Size::new(0, 4),
        ..good
    };
    assert!(matches!(refused(&mut pair, zero, 1), Refusal::BadSize));
    assert!(matches!(refused(&mut pair, good, 2), Refusal::BadPlanes));
    let gap = ImageSpec {
        planes: [None, good.planes[0], None, None],
        ..good
    };
    assert!(matches!(refused(&mut pair, gap, 1), Refusal::BadPlanes));
    let other = ImageSpec {
        modifier: SCANOUT_ONLY,
        ..good
    };
    assert!(matches!(
        refused(&mut pair, other, 1),
        Refusal::FormatNotOffered {
            format: Fourcc::XRGB8888,
            modifier: SCANOUT_ONLY
        }
    ));
    let window = WindowSpec::new("grid", "t", SIZE);
    for limits in [
        Limits::Between(SIZE, Size::new(1, 1)),
        Limits::Between(Size::new(0, 1), SIZE),
    ] {
        let refusal = pair.session.open(&window.clone().limits(limits), 1);
        assert!(matches!(refusal, Err(Refusal::BadSize)));
    }
}

#[test]
fn a_full_buffer_refuses_whole_and_says_when_there_is_room() {
    let mut pair = Pair::whole().connected();
    let window = pair.window();
    pair.told();
    let mut titles = 0;
    let refusal = loop {
        match pair.session.set_title(window, "a title of some length") {
            Ok(()) => titles += 1,
            Err(refusal) => break refusal,
        }
    };
    assert!(matches!(refusal, RequestError::Full));
    assert!(titles > 100, "{titles}");
    let waiting = pair.session.offer().expect("titles").bytes.len();
    assert_eq!(waiting % titles, 0, "whole messages only");
    assert!(pair.import(SIZE).is_ok_and(|_| true) || waiting + 88 > 16 * 1024);
    // Closing is never refused: it is put off.
    pair.session.close(window);
    assert_eq!(pair.session.next_event(), None, "no room yet");
    pair.talk().expect("it reads again");
    assert!(pair.told().contains(&Event::Room));
    assert!(pair.session.is_closed(window));
    assert!(pair.peer.windows.is_empty());
}

#[test]
fn descriptors_go_at_most_28_at_a_time() {
    let mut pair = Pair::whole().connected();
    let mut images = 0;
    while pair.import(SIZE).is_ok() {
        images += 1;
    }
    assert_eq!(images, 32, "64 descriptors wait at most");
    let mut calls = Vec::new();
    while let Some(offer) = pair.session.offer() {
        let (count, bytes) = (offer.fds().len(), offer.bytes.to_vec());
        calls.push(count);
        pair.peer.read(&bytes);
        pair.session.sent(bytes.len());
    }
    assert_eq!(calls, [28, 28, 8]);
    assert_eq!(pair.peer.fds_named.len(), 64);
}

#[test]
fn numbers_are_used_again_only_when_the_compositor_says_so() {
    let mut pair = Pair::whole().connected();
    let window = pair.window();
    let images: [_; 2] = pair.images();
    let mut feedbacks = Vec::new();
    for turn in 0..40 {
        let image = images[turn % 2];
        let frame = pair.show(window, image);
        feedbacks.push(frame.feedback);
        pair.session.released(image).expect("held");
        // The peer asserts that a new object's number is not in use.
        if turn % 3 == 2 {
            for frame in pair.peer.frames.split_off(0) {
                pair.peer.present(frame, 1);
            }
            pair.talk().expect("it lives");
        }
    }
    feedbacks.sort_unstable();
    feedbacks.dedup();
    assert!(feedbacks.len() <= 4, "{feedbacks:?}");
}

#[test]
fn unread_news_is_bounded_and_the_rest_waits() {
    let mut pair = Pair::whole().connected();
    let window = pair.window();
    let [image] = pair.images();
    pair.told();
    let toplevel = pair.peer.windows[0].toplevel;
    pair.peer.tell(toplevel, &xdg_toplevel::Event::close {});
    for _ in 0..200 {
        pair.session
            .frame(window, image, PLAIN)
            .expect("free")
            .commit();
        let bytes = pair.session.offer().expect("a frame").bytes.to_vec();
        pair.session.sent(bytes.len());
        pair.peer.read(&bytes);
        let frame = *pair.peer.frames.last().expect("it");
        pair.peer.skip(frame);
        let (bytes, _) = pair.peer.take();
        pair.session.space()[..bytes.len()].copy_from_slice(&bytes);
        pair.session.received(bytes.len(), []);
        pair.session.step().expect("read"); // and no event is taken
        pair.session.released(image).expect("held");
    }
    let told = pair.told();
    assert_eq!(told[0], Event::CloseAsked { surface: window });
    assert_eq!(told.len(), 65);
    let Event::Released { frame, .. } = told[64] else {
        panic!("the newest is kept");
    };
    assert_eq!(frame.get(), 200);
}

#[test]
fn the_connections_end_is_told_after_what_came_before_it_and_ever_after() {
    let ended = |end: &dyn Fn(&mut Pair)| {
        let mut pair = Pair::whole().connected();
        let window = pair.window();
        pair.told();
        let shown = pair.peer.windows[0];
        pair.peer.configure(shown, (9, 9), &[]);
        end(&mut pair);
        let first = pair.talk().expect_err("it ended");
        assert!(matches!(pair.told[..], [Event::Resized { .. }]));
        for _ in 0..3 {
            let again = pair.session.step().expect_err("it has ended");
            assert_eq!(again.to_string(), first.to_string());
        }
        assert!(matches!(
            pair.session.ask_draw(window),
            Err(RequestError::Broken)
        ));
        assert!(pair.session.offer().is_none());
        first
    };
    let error = ended(&|pair| {
        pair.peer.tell(
            1,
            &wl_display::Event::error {
                object_id: ObjectId::DISPLAY,
                code: 3,
                message: "out of teeth".into(),
            },
        );
    });
    let PollError::Protocol {
        interface: "wl_display",
        code: 3,
        message,
    } = error
    else {
        panic!("{error}");
    };
    assert_eq!(&*message, "out of teeth");

    let withdrawn = ended(&|pair| {
        // The fourth of the peer's list, whose registry is object 2.
        pair.peer
            .tell(2, &wl_registry::Event::global_remove { name: 4 });
    });
    assert!(matches!(
        withdrawn,
        PollError::Withdrawn {
            what: "wp_linux_drm_syncobj_manager_v1"
        }
    ));
    for bad in [
        [0u32, 8 << 16],
        [1, 4 << 16],
        [1000, 8 << 16],
        [1, 8 << 16 | 9],
    ] {
        let malformed = ended(&move |pair| {
            pair.peer
                .out
                .extend(bad.iter().flat_map(|w| w.to_ne_bytes()));
        });
        assert!(matches!(malformed, PollError::Malformed(_)), "{bad:x?}");
    }
}

#[test]
fn the_reason_still_unread_outranks_a_hang_up() {
    let mut pair = Pair::whole().connected();
    let mut bytes = Vec::new();
    wl_display::Event::error {
        object_id: ObjectId::DISPLAY,
        code: 1,
        message: "why".into(),
    }
    .write(ObjectId::DISPLAY, &mut bytes);
    pair.session.space()[..bytes.len()].copy_from_slice(&bytes);
    pair.session.received(bytes.len(), []);
    pair.session.ended(PollError::Closed);
    for _ in 0..2 {
        let end = pair.session.step().expect_err("it ended");
        assert!(matches!(end, PollError::Protocol { code: 1, .. }), "{end}");
    }
    let mut pair = Pair::whole().connected();
    pair.session.ended(PollError::Closed);
    assert!(matches!(pair.session.step(), Err(PollError::Closed)));
}

#[test]
fn a_descriptor_that_did_not_come_or_too_many_end_it() {
    let mut pair = Pair::whole().connected();
    let feedback = pair.peer.object(Kind::zwp_linux_dmabuf_feedback_v1);
    pair.peer.formats(feedback, true);
    pair.peer.out_fds.clear();
    assert!(matches!(pair.talk(), Err(PollError::Malformed(_))));

    let mut pair = Pair::whole().connected();
    pair.session.received(0, 0..65);
    assert!(matches!(pair.session.step(), Err(PollError::Malformed(_))));
}

#[test]
fn formats_sent_again_are_told_only_when_they_differ() {
    let mut pair = Pair::whole().connected();
    pair.told();
    let feedback = pair.peer.object(Kind::zwp_linux_dmabuf_feedback_v1);
    // The table need not come again.
    pair.peer.formats(feedback, false);
    pair.talk().expect("read");
    assert_eq!(pair.told(), []);
    let before = pair.session.formats().cloned();
    use devlib_wayland::wire::zwp_linux_dmabuf_feedback_v1::Event as Feedback;
    for event in [
        Feedback::tranche_target_device {
            device: 5u64.to_ne_bytes().into(),
        },
        Feedback::tranche_flags { flags: 2 },
        Feedback::tranche_done {},
        Feedback::done {},
    ] {
        pair.peer.tell(feedback, &event);
    }
    pair.talk().expect("read");
    assert_eq!(pair.told(), [Event::FormatsChanged]);
    assert_ne!(pair.session.formats(), before.as_ref());
}

#[test]
fn every_mode_is_asked_in_whole() {
    let mut pair = Pair::whole().connected();
    let window = pair.window();
    for (mode, last) in [
        (Mode::Normal, "xdg_toplevel.unset_maximized"),
        (Mode::Maximised, "xdg_toplevel.set_maximized"),
        (Mode::Fullscreen, "xdg_toplevel.set_fullscreen"),
        (Mode::Minimised, "xdg_toplevel.set_minimized"),
    ] {
        pair.session.set_mode(window, mode).expect("room");
        pair.talk().expect("read");
        assert_eq!(pair.peer.requests.last().expect("one"), last);
    }
    // A title is cut at a character's end.
    let long = "£".repeat(2_000);
    pair.session.set_title(window, &long).expect("room");
    pair.talk().expect("read");
}

#[test]
fn a_text_goes_up_to_its_first_nul() {
    let mut pair = Pair::whole().connected();
    let spec = WindowSpec::new("gr\0id", "SPX\0 options", SIZE);
    let window = pair.session.open(&spec, 1).expect("room");
    pair.session.set_title(window, "a\0b").expect("room");
    let sent = pair.session.offer().expect("the window").bytes.to_vec();
    let holds = |text: &[u8]| sent.windows(text.len()).any(|at| at == text);
    // Each with its length, the NUL that ends it counted.
    assert!(holds(b"\x03\0\0\0gr\0\0") && holds(b"\x04\0\0\0SPX\0") && holds(b"\x02\0\0\0a\0\0\0"));
    assert!(!holds(b"options"));
}

#[test]
fn noise_never_panics_and_always_ends_typed() {
    for seed in 1..=if cfg!(miri) { 20 } else { 3_000 } {
        let mut next = numbers(seed);
        let mut pair = Pair::with(Seat::KeyboardAndPointer, || usize::MAX).connected();
        let window = pair.window();
        let [image] = pair.images();
        pair.show(window, image);
        let surface = pair.peer.windows[0].surface;
        pair.peer.focus(surface, &[]);
        pair.peer.come(surface, 70, (1.0, 1.0));
        pair.talk().expect("it lives");
        for _ in 0..8 {
            // Mostly well-formed headers about objects that are there, with noise inside.
            let len = 8 + 4 * u32::try_from(next() % 12).expect("small");
            let on = u32::try_from(next() % 32).expect("small");
            let op = u32::try_from(next() % 11).expect("small");
            let mut message = [on.to_ne_bytes(), (len << 16 | op).to_ne_bytes()].concat();
            while message.len() < len as usize {
                let word = if next().is_multiple_of(2) {
                    next() % 16
                } else {
                    next()
                };
                message.extend_from_slice(&word.to_ne_bytes()[..4]);
            }
            pair.session.space()[..message.len()].copy_from_slice(&message);
            let fds = u32::try_from(next() % 2).expect("small");
            pair.session.received(message.len(), 0..fds);
            loop {
                match pair.session.step() {
                    Ok(Step::Table { .. }) => pair.session.table(&[0; 48]),
                    Ok(Step::Keymap { .. }) => pair.session.set_keymap(&message),
                    Ok(Step::Idle) | Err(_) => break,
                }
            }
            while pair.session.next_event().is_some() {}
            while pair.session.next_input().is_some() {}
        }
    }
}
