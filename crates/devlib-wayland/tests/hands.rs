//! The keyboard, the pointer and the cursor: the session alone fed bytes, then over a socket.

mod common;
#[path = "common/pair.rs"]
mod pair;

use core::time::Duration;

use common::hands::{LAYOUT, REPEAT, SEAT};
use common::peer::Peer;
use common::{hands, peer, rig};
use devlib::test_util::{Watch, absent};
use devlib_wayland::wire::{
    Fixed, Kind, wl_keyboard, wl_pointer, wl_registry, wl_seat,
    wp_cursor_shape_device_v1 as cursor, xdg_toplevel::resize_edge,
};
use devlib_wayland::{
    Button, Cursor, Edge, Event, Key, KeyCode, Modifiers, Point, Pointer, RequestError, Seat,
    SurfaceId,
};
use pair::{Fd, Pair};
use worldports::{Clock, Timestamp, World};
use worldports_host::Host;

const A: u32 = 30;
const SHIFT: u32 = 42;

/// A connection that asked for all input, its window, and the window's number at the peer.
fn both() -> (Pair, SurfaceId, u32) {
    let mut pair = Pair::with(Seat::KeyboardAndPointer, || 7).connected();
    let window = pair.window();
    let surface = pair.peer.windows[0].surface;
    pair.told();
    (pair, window, surface)
}

/// What the user did, as the session tells it.
fn input(pair: &mut Pair) -> Vec<Event> {
    pair.talk().expect("it lives");
    core::iter::from_fn(|| pair.session.next_input()).collect()
}

fn pointers(pair: &mut Pair) -> Vec<Pointer> {
    let pointer = |event| match event {
        Event::Pointer(pointer) => pointer,
        other => panic!("{other:?}"),
    };
    input(pair).into_iter().map(pointer).collect()
}

fn lifted(event: &Event) -> Option<Key> {
    match event {
        Event::Key(key) => Some(*key),
        _ => None,
    }
}

fn code(key: u32) -> KeyCode {
    KeyCode(u16::try_from(key).expect("small"))
}

fn now() -> Timestamp {
    Host.clock().now()
}

#[test]
fn only_the_input_asked_for_is_made() {
    for (seat, keyboard, pointer) in [
        (Seat::None, 0, 0),
        (Seat::Keyboard, 1, 0),
        (Seat::Pointer, 0, 1),
        (Seat::KeyboardAndPointer, 1, 1),
    ] {
        let pair = Pair::with(seat, || usize::MAX).connected();
        let made = |what| pair.peer.requests.iter().filter(|r| **r == what).count();
        assert_eq!(made("wl_seat.get_keyboard"), keyboard, "{seat:?}");
        assert_eq!(made("wl_seat.get_pointer"), pointer, "{seat:?}");
        assert_eq!(pair.session.keymap().is_some(), keyboard == 1, "{seat:?}");
    }
    // What is not asked for is not missed, and what is asked for is named.
    for (seat, refused) in [(Seat::Keyboard, false), (Seat::Pointer, true)] {
        let mut pair = Pair::with(seat, || usize::MAX);
        pair.peer.absent = Some("wp_cursor_shape_manager_v1");
        pair.talk().expect("it lives");
        assert_eq!(pair.session.is_ready(), !refused, "{seat:?}");
    }
}

#[test]
fn keys_are_told_to_the_window_that_has_the_keyboard() {
    let (mut pair, window, surface) = both();
    let text = pair.session.keymap().map(|text| text.as_bytes());
    assert_eq!(text, LAYOUT.strip_suffix(b"\0"), "without its end");

    pair.peer.key(A, true);
    assert_eq!(input(&mut pair), [], "no window has the keyboard");
    pair.peer.focus(surface, &[A, SHIFT]);
    pair.peer.keyboard(&wl_keyboard::Event::modifiers {
        serial: 5,
        mods_depressed: 1,
        mods_latched: 0,
        mods_locked: 2,
        group: 1,
    });
    pair.peer.key(A, true);
    pair.peer.key(A, false);
    let [Event::Focus { surface: of, keys }, down, up] = input(&mut pair)[..] else {
        panic!("a focus and two keys");
    };
    assert_eq!(of, window);
    assert_eq!(keys.as_slice(), [A, SHIFT].map(code));
    let key = lifted(&down).expect("a key");
    let held = key.modifiers;
    assert_eq!((key.surface, key.code), (window, code(A)));
    assert!(key.down && !key.repeat);
    assert!(held.shift() && held.caps_lock() && !held.control() && !held.alt() && !held.logo());
    assert_eq!(held.layout, 1);
    let up = lifted(&up).expect("a key");
    assert_eq!(up, Key { down: false, ..key });

    pair.peer.keyboard(&wl_keyboard::Event::leave {
        serial: 6,
        surface: devlib_wayland::wire::ObjectId::new(surface).expect("one"),
    });
    pair.peer.key(A, true);
    assert_eq!(input(&mut pair), [Event::Unfocus { surface: window }]);
}

#[test]
fn a_held_key_repeats_by_the_clock_it_is_given() {
    let (mut pair, _, surface) = both();
    let (start, ms) = (now(), Duration::from_millis);
    let delay = ms(REPEAT.1.cast_unsigned().into());
    let interval = Duration::from_secs(1) / REPEAT.0.cast_unsigned();
    // How many keys one look at `at` tells.
    let look = |pair: &mut Pair, at: Duration| {
        pair.session.tick(start + at);
        input(pair).iter().filter_map(lifted).count()
    };
    pair.peer.focus(surface, &[A]);
    input(&mut pair);
    assert!(!pair.session.holds_key(), "a key held from before");

    pair.peer.key(A, true);
    assert_eq!(input(&mut pair).len(), 1);
    assert!(pair.session.holds_key());
    assert_eq!(look(&mut pair, ms(0)), 0);
    assert_eq!(pair.session.next_repeat(), Some(start + delay));
    assert_eq!(look(&mut pair, delay - ms(1)), 0);
    assert_eq!(look(&mut pair, delay), 1);
    assert_eq!(look(&mut pair, delay), 0, "one for each time");
    assert_eq!(look(&mut pair, delay + interval), 1);
    // A program that stood still for a second gets one, not 25.
    assert_eq!(look(&mut pair, ms(2000)), 1);
    assert_eq!(look(&mut pair, ms(2000)), 0);
    // While one is unread no other is made.
    pair.session.tick(start + ms(3000));
    pair.session.tick(start + ms(4000));
    assert_eq!(pair.session.next_repeat(), None);
    let repeats: Vec<_> = input(&mut pair).iter().filter_map(lifted).collect();
    assert!(matches!(
        repeats[..],
        [Key {
            repeat: true,
            down: true,
            ..
        }]
    ));

    // A modifier does not repeat, and does not stop what does; another key takes its place.
    pair.peer.key(SHIFT, true);
    input(&mut pair);
    pair.session.tick(start + ms(5000));
    let repeats: Vec<_> = input(&mut pair).iter().filter_map(lifted).collect();
    assert!(matches!(
        repeats[..],
        [Key {
            code: KeyCode(30),
            ..
        }]
    ));
    pair.peer.key(A + 1, true);
    pair.peer.key(A, false);
    input(&mut pair);
    assert!(pair.session.holds_key(), "the newer one is down");
    pair.peer.key(A + 1, false);
    input(&mut pair);
    assert!(!pair.session.holds_key());

    // A compositor may turn it off.
    pair.peer
        .keyboard(&wl_keyboard::Event::repeat_info { rate: 0, delay: 1 });
    pair.peer.key(A, true);
    input(&mut pair);
    assert!(!pair.session.holds_key());
}

#[test]
fn nothing_but_the_keyboard_changes_when_a_held_key_repeats() {
    let (mut pair, window, surface) = both();
    let (start, ms) = (now(), Duration::from_millis);
    let seat = pair.peer.object(Kind::wl_seat);
    let (rate, delay) = REPEAT;
    pair.peer.focus(surface, &[]);
    pair.peer.key(A, true);
    input(&mut pair);
    pair.session.tick(start);
    let due = start + ms(delay.cast_unsigned().into());
    assert_eq!(pair.session.next_repeat(), Some(due));

    pair.peer.come(surface, 70, (1.0, 1.0));
    pair.peer.button(71, 0x110, true);
    pair.peer.moment();
    pair.peer.motion((2.0, 2.0));
    pair.peer.go(surface);
    pair.peer.moment();
    pair.peer.key(SHIFT, true);
    pair.peer.keyboard(&wl_keyboard::Event::modifiers {
        serial: 5,
        mods_depressed: 1,
        mods_latched: 0,
        mods_locked: 0,
        group: 0,
    });
    pair.peer.key(SHIFT, false);
    // A key that was down before, let go.
    pair.peer.key(A + 5, false);
    pair.peer.seat_has(seat);
    pair.peer
        .keyboard(&wl_keyboard::Event::repeat_info { rate, delay });
    let keyboard = pair.peer.object(Kind::wl_keyboard);
    pair.peer.send_layout(keyboard);
    let shown = pair.peer.windows[0];
    pair.peer.configure(shown, (700, 500), &[]);
    pair.session.set_cursor(Cursor::Text);
    assert_eq!(input(&mut pair).len(), 5);
    pair.told();
    pair.session.tick(start + ms(300));
    assert_eq!(pair.session.next_repeat(), Some(due), "as it was");
    pair.session.tick(due);
    let [Event::Key(key)] = input(&mut pair)[..] else {
        panic!("one repeat")
    };
    assert!(key.repeat && key.code == code(A) && key.surface == window);

    // The keyboard's going, and coming back with the key still down, ends it.
    pair.peer.focus(surface, &[A]);
    input(&mut pair);
    assert!(!pair.session.holds_key());
}

#[test]
fn what_the_pointer_did_at_one_moment_is_one_event() {
    let (mut pair, window, surface) = both();
    pair.peer.come(surface, 70, (10.5, 20.25));
    assert_eq!(pointers(&mut pair), [], "the moment is not over");
    pair.peer.moment();
    let [came] = pointers(&mut pair)[..] else {
        panic!("one moment")
    };
    assert!(came.entered && !came.exited && came.surface == window);
    assert_eq!(came.at, Point { x: 10.5, y: 20.25 });

    // Moved, pressed and scrolled at once.
    pair.peer.motion((11.0, 21.0));
    pair.peer.button(71, 0x110, true);
    let (vertical, horizontal) = (
        wl_pointer::axis::VERTICAL_SCROLL,
        wl_pointer::axis::HORIZONTAL_SCROLL,
    );
    for event in [
        wl_pointer::Event::axis_source {
            axis_source: wl_pointer::axis_source::WHEEL,
        },
        wl_pointer::Event::axis_value120 {
            axis: vertical,
            value120: 120,
        },
        wl_pointer::Event::axis {
            time: 0,
            axis: vertical,
            value: Fixed(15 * 256),
        },
        wl_pointer::Event::axis {
            time: 0,
            axis: vertical,
            value: Fixed(128),
        },
        wl_pointer::Event::axis_stop {
            time: 0,
            axis: horizontal,
        },
        wl_pointer::Event::frame {},
    ] {
        pair.peer.pointer(&event);
    }
    let [did] = pointers(&mut pair)[..] else {
        panic!("one moment")
    };
    assert_eq!(did.at, Point { x: 11.0, y: 21.0 });
    assert!(!did.entered && !did.exited);
    let buttons: Vec<_> = did.buttons().collect();
    assert!(matches!(buttons[..], [change] if change.is_down() && change.button == Button::LEFT));
    assert_eq!(did.scroll.distance, [0.0, 15.5]);
    assert_eq!(did.scroll.steps120, [0, 120]);
    assert_eq!(did.scroll.ended, [true, false]);
    assert!(!did.scroll.finger);

    // More buttons in one moment than one event holds: the rest come in the next.
    for button in 0..6 {
        pair.peer.button(72 + button, 0x110 + button, false);
    }
    pair.peer.moment();
    let counts: Vec<_> = pointers(&mut pair)
        .iter()
        .map(|pointer| pointer.buttons().count())
        .collect();
    assert_eq!(counts, [4, 2]);
}

#[test]
fn a_pointer_that_goes_from_one_window_to_another_is_told_to_both() {
    let (mut pair, first, at_first) = both();
    let second = pair.window();
    let at_second = pair.peer.windows[1].surface;
    pair.told();
    pair.peer.come(at_first, 70, (1.0, 1.0));
    pair.peer.moment();
    pair.peer.go(at_first);
    pair.peer.come(at_second, 71, (2.0, 2.0));
    pair.peer.moment();
    let told: Vec<_> = pointers(&mut pair)
        .iter()
        .map(|pointer| (pointer.surface, pointer.entered, pointer.exited))
        .collect();
    assert_eq!(
        told,
        [
            (first, true, false),
            (first, false, true),
            (second, true, false)
        ]
    );
    // A window that is closed is told of no more.
    pair.session.close(second);
    pair.peer.motion((3.0, 3.0));
    pair.peer.moment();
    pair.peer.focus(at_second, &[]);
    assert_eq!(input(&mut pair), []);
}

#[test]
fn the_cursor_is_set_each_time_the_pointer_comes() {
    let (mut pair, _, surface) = both();
    pair.session.set_cursor(Cursor::Text);
    pair.talk().expect("it lives");
    assert_eq!(pair.peer.hands.cursors, [], "the pointer is elsewhere");
    pair.peer.come(surface, 70, (1.0, 1.0));
    pair.talk().expect("it lives");
    pair.session.set_cursor(Cursor::Crosshair);
    pair.session.set_cursor(Cursor::Crosshair);
    pair.talk().expect("it lives");
    pair.peer.go(surface);
    pair.peer.come(surface, 75, (1.0, 1.0));
    pair.talk().expect("it lives");
    let (text, cross) = (cursor::shape::TEXT, cursor::shape::CROSSHAIR);
    assert_eq!(
        pair.peer.hands.cursors,
        [(70, text), (70, cross), (75, cross)]
    );
}

#[test]
fn a_press_starts_a_drag() {
    let (mut pair, window, surface) = both();
    pair.peer.come(surface, 70, (1.0, 1.0));
    pair.peer.button(71, 0x110, true);
    pair.peer.moment();
    let press = pointers(&mut pair)[0].buttons().find_map(|b| b.press);
    let press = press.expect("a press");
    pair.session.start_move(window, press).expect("room");
    for (edge, _) in EDGES {
        pair.session
            .start_resize(window, press, edge)
            .expect("room");
    }
    pair.talk().expect("it lives");
    let mut drags = vec![(71, 0)];
    drags.extend(EDGES.map(|(_, number)| (71, number)));
    assert_eq!(pair.peer.hands.drags, drags);

    let mut none = Pair::whole().connected();
    let other = none.window();
    let refused = none.session.start_move(other, press);
    assert!(matches!(refused, Err(RequestError::OtherConnection)));
}

/// Each edge, and the protocol's number of it.
const EDGES: [(Edge, u32); 8] = [
    (Edge::Top, resize_edge::TOP),
    (Edge::Bottom, resize_edge::BOTTOM),
    (Edge::Left, resize_edge::LEFT),
    (Edge::TopLeft, resize_edge::TOP_LEFT),
    (Edge::BottomLeft, resize_edge::BOTTOM_LEFT),
    (Edge::Right, resize_edge::RIGHT),
    (Edge::TopRight, resize_edge::TOP_RIGHT),
    (Edge::BottomRight, resize_edge::BOTTOM_RIGHT),
];

#[test]
fn a_flood_delays_nothing_else_and_never_loses_a_key_unsaid() {
    let (mut pair, window, surface) = both();
    let [image] = pair.images();
    pair.show(window, image);
    pair.told();
    pair.peer.focus(surface, &[]);
    pair.peer.come(surface, 70, (0.0, 0.0));
    pair.peer.moment();
    // Movement alone is never lost: the last place is the true one.
    for x in 0..2000_u16 {
        pair.peer.motion((f32::from(x), 0.0));
        pair.peer.moment();
    }
    pair.session.released(image).expect("held");
    pair.talk().expect("it lives");
    assert!(
        matches!(pair.told[..], [Event::Released { .. }]),
        "told before any input: {:?}",
        pair.told
    );
    let told = input(&mut pair);
    assert_eq!(told.len(), 256);
    let Some(Event::Pointer(last)) = told.last() else {
        panic!("a movement")
    };
    assert!(last.at.x > 1998.5, "{last:?}");
    // Keys past the room are: it is said, with who has the keyboard and the pointer.
    for _ in 0..200 {
        pair.peer.key(A, true);
        pair.peer.key(A, false);
    }
    let told = input(&mut pair);
    let lost = Event::InputLost {
        keyboard: Some(window),
        pointer: Some(window),
    };
    let at = told.iter().position(|event| *event == lost);
    assert_eq!(at, Some(0), "what came before went with it");
    let after = told.iter().filter_map(lifted).count();
    assert_eq!(after, 400 - 257, "and what came after is whole");
}

#[test]
fn a_press_is_not_lost_to_a_movement_and_a_lost_key_does_not_repeat() {
    let (mut pair, window, surface) = both();
    pair.peer.focus(surface, &[]);
    pair.peer.come(surface, 70, (0.0, 0.0));
    pair.peer.moment();
    for _ in 0..126 {
        pair.peer.key(A, true);
        pair.peer.key(A, false);
    }
    pair.peer.key(A, true);
    pair.peer.button(71, 0x110, true);
    pair.peer.moment();
    pair.talk().expect("it lives");
    assert!(pair.session.holds_key(), "all 256 are kept");
    pair.peer.motion((5.0, 5.0));
    pair.peer.moment();
    let lost = Event::InputLost {
        keyboard: Some(window),
        pointer: Some(window),
    };
    assert_eq!(input(&mut pair), [lost]);
    assert!(!pair.session.holds_key(), "it is to be taken for up");
}

#[test]
fn what_the_seat_loses_is_let_go() {
    let (mut pair, window, surface) = both();
    pair.peer.focus(surface, &[]);
    pair.peer.come(surface, 70, (1.0, 1.0));
    pair.peer.moment();
    input(&mut pair);
    let seat = pair.peer.object(Kind::wl_seat);
    let tell = |peer: &mut Peer<Fd>, has| {
        peer.hands.has = has;
        peer.seat_has(seat);
    };
    tell(&mut pair.peer, wl_seat::capability::KEYBOARD);
    let [Event::Pointer(left)] = input(&mut pair)[..] else {
        panic!("it left")
    };
    assert!(left.exited && left.surface == window);
    // Plugged in again, and then the whole seat goes.
    tell(&mut pair.peer, 3);
    assert_eq!(input(&mut pair), []);
    pair.peer.come(surface, 80, (1.0, 1.0));
    pair.peer.moment();
    assert_eq!(pointers(&mut pair).len(), 1);
    let registry = pair.peer.object(Kind::wl_registry);
    pair.peer
        .tell(registry, &wl_registry::Event::global_remove { name: SEAT });
    let told = input(&mut pair);
    assert!(
        matches!(told[..], [Event::Unfocus { .. }, Event::Pointer(left)] if left.exited),
        "{told:?}"
    );
    let released = |what| pair.peer.requests.iter().filter(|r| **r == what).count();
    assert_eq!(released("wl_pointer.release"), 2);
    assert_eq!(released("wl_keyboard.release"), 1);
}

#[test]
fn a_place_is_told_in_the_windows_units_and_found_in_pixels() {
    let mut pair = Pair::with(Seat::Pointer, || usize::MAX).connected();
    pair.peer.scale = 180;
    let window = pair.window();
    pair.told();
    let at = pair.session.to_pixels(window, Point { x: 10.0, y: 3.0 });
    assert_eq!(at, Point { x: 15.0, y: 4.5 });
}

#[test]
fn each_cursor_has_the_protocols_number() {
    let same = [
        (Cursor::Default, cursor::shape::DEFAULT),
        (Cursor::Text, cursor::shape::TEXT),
        (Cursor::NotAllowed, cursor::shape::NOT_ALLOWED),
        (Cursor::EResize, cursor::shape::E_RESIZE),
        (Cursor::NwseResize, cursor::shape::NWSE_RESIZE),
        (Cursor::ZoomOut, cursor::shape::ZOOM_OUT),
        (Cursor::AllResize, cursor::shape::ALL_RESIZE),
    ];
    for (cursor, number) in same {
        assert_eq!(cursor as u32, number, "{cursor:?}");
    }
}

#[test]
#[cfg_attr(miri, ignore = "a real socket")]
fn a_held_key_wakes_a_sleeper() {
    let Some(rig) = rig::Rig::start() else {
        return absent("a render node");
    };
    let w = rig::world(&Watch::families(&["os"]), Some(rig.socket.clone()));
    let comp = rig.connect(&w);
    let window = rig::window(&w, &comp);
    let poll = || comp.poll_by(rig::soon(&w)).expect("it lives");
    rig.until(|served| {
        let surface = served.peer.windows.first()?.surface;
        let rate = wl_keyboard::Event::repeat_info {
            rate: 100,
            delay: 30,
        };
        served.peer.keyboard(&rate);
        served.peer.focus(surface, &[]);
        served.peer.key(A, true);
        Some(())
    });
    while !matches!(poll(), Some(Event::Focus { .. })) {}
    let text = comp.keymap().expect("it came before the focus");
    assert_eq!(Some(text.as_bytes()), LAYOUT.strip_suffix(b"\0"));
    let start = w.clock().now();
    let keys: Vec<_> = (0..4)
        .map(|_| lifted(&poll().expect("in time")).expect("a key"))
        .collect();
    let took = w.clock().now() - start;
    assert!(took >= Duration::from_millis(45), "{took:?}");
    assert_eq!(
        keys.iter().map(|key| key.repeat).collect::<Vec<_>>(),
        [false, true, true, true]
    );
    assert_eq!(keys[0].modifiers, Modifiers::default());
    assert_eq!(keys[0].surface, window.id());
    // The sleep's own end is kept while the key is held.
    let early = w.clock().now() + Duration::from_millis(2);
    while comp.poll_by(early).expect("it lives").is_some() {}
    assert!(w.clock().now() >= early);
}
