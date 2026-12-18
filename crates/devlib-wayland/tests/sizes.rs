//! Sizes, scales, and the part of an image a window shows: the session alone, fed bytes.

#[path = "common/hands.rs"]
mod hands;
#[path = "common/pair.rs"]
mod pair;
#[path = "common/peer.rs"]
mod peer;

use devlib_wayland::wire::xdg_toplevel;
use devlib_wayland::{
    Bar, Event, FrameSpec, Limits, PollError, Rect, RequestError, Size, States, WindowSpec,
};
use pair::{Pair, SIZE};

/// All of the picture, all of it new.
const PLAIN: FrameSpec<'static> = FrameSpec {
    part: None,
    changed: None,
    ask_draw: false,
};

#[test]
fn a_size_counts_once_the_program_has_seen_it() {
    let mut pair = Pair::whole().connected();
    let window = pair
        .session
        .open(&WindowSpec::new("grid", "t", SIZE), 1)
        .expect("room");
    let [image] = pair.images();
    let shown = pair.peer.windows[0];
    // The peer says two more sizes before the program looks: only the newest is told.
    for size in [(1, 1), (700, 300)] {
        pair.peer.configure(shown, size, &[]);
    }
    pair.session.space(); // nothing is read yet
    assert_eq!(pair.session.size(window), SIZE);
    pair.talk().expect("read");
    assert_eq!(pair.session.size(window), Size::new(700, 300));
    pair.show(window, image);

    // Read but not yet told: the old size is still the one that is acknowledged.
    let serial = pair
        .peer
        .configure(shown, (800, 500), &[xdg_toplevel::state::MAXIMIZED]);
    let (bytes, _) = pair.peer.take();
    pair.session.space()[..bytes.len()].copy_from_slice(&bytes);
    pair.session.received(bytes.len(), []);
    pair.session.step().expect("read");
    assert_eq!(pair.session.size(window), Size::new(700, 300));
    pair.told();
    assert_eq!(pair.session.size(window), Size::new(800, 500));
    assert!(pair.session.states(window).maximised);

    // An image of the old size fills the new one, and acknowledges it.
    pair.session.released(image).expect("held");
    let frame = pair.show(window, image);
    assert_eq!(
        (frame.acknowledged, frame.size),
        (Some(serial), Some((800, 500)))
    );

    // A size of zero leaves the choice to the window.
    pair.peer.configure(shown, (0, 0), &[]);
    pair.talk().expect("read");
    assert_eq!(pair.session.size(window), SIZE);
}

#[test]
fn a_scale_gives_the_window_more_pixels_and_no_other_size() {
    let mut pair = Pair::whole().connected();
    pair.peer.scale = 180;
    let window = pair.window();
    let resized = |size, pixels| Event::Resized {
        surface: window,
        size,
        pixels,
        states: States {
            tiled: true,
            ..States::default()
        },
        bar: Bar::Theirs,
    };
    assert_eq!(pair.told(), [resized(SIZE, Size::new(960, 600))]);
    let image = pair.import(Size::new(960, 600)).expect("room");
    pair.talk().expect("taken");
    pair.told();
    let frame = pair.show(window, image);
    assert_eq!(
        (frame.part, frame.size),
        (None, Some((640, 400))),
        "one to one"
    );

    // How large it may become, in the monitor's pixels too.
    let shown = pair.peer.windows[0];
    assert_eq!(pair.session.most_pixels(window), None);
    let bounds = xdg_toplevel::Event::configure_bounds {
        width: 1000,
        height: 700,
    };
    pair.peer.tell(shown.toplevel, &bounds);
    pair.peer.configure(shown, (640, 400), &[]);
    pair.talk().expect("read");
    let most = Some(Size::new(1500, 1050));
    assert_eq!(pair.session.most_pixels(window), most);
    pair.session.released(image).expect("held");
    pair.show(window, image);
    pair.told();

    // Another monitor: a scale alone is told once, and has nothing to acknowledge.
    pair.peer.scale = 150;
    pair.peer.rescale(shown.scale);
    pair.peer.rescale(shown.scale);
    pair.talk().expect("read");
    assert_eq!(pair.told(), [resized(SIZE, Size::new(800, 500))]);
    assert_eq!(pair.session.pixels(window), Size::new(800, 500));
    pair.session.released(image).expect("held");
    assert_eq!(pair.show(window, image).acknowledged, None);

    // Half a pixel is rounded away from zero, and no window has less than one.
    pair.peer.configure(shown, (2, 1), &[]);
    pair.peer.scale = 30;
    pair.peer.rescale(shown.scale);
    pair.talk().expect("read");
    assert_eq!(pair.session.pixels(window), Size::new(1, 1));

    pair.peer.scale = 0;
    pair.peer.rescale(shown.scale);
    assert!(matches!(pair.talk(), Err(PollError::Malformed(_))));
}

#[test]
fn the_program_sizes_its_window_until_the_compositor_does() {
    use xdg_toplevel::state::{ACTIVATED, FULLSCREEN, MAXIMIZED, RESIZING};
    let mut pair = Pair::whole().connected();
    pair.peer.scale = 180;
    let window = pair
        .session
        .open(&WindowSpec::new("grid", "t", SIZE), 1)
        .expect("room");
    let set = |pair: &mut Pair, width, height| {
        let waits = |pair: &mut Pair| pair.session.offer().map(|offer| offer.bytes.len());
        let before = waits(pair);
        let set = pair.session.set_size(window, Size::new(width, height));
        assert_eq!(waits(pair), before, "nothing is sent yet");
        set
    };
    assert!(matches!(
        set(&mut pair, 300, 200),
        Err(RequestError::NoSize)
    ));
    pair.talk().expect("it opens");
    let [image] = pair.images();
    let shown = pair.peer.windows[0];
    pair.peer.configure(shown, (640, 400), &[ACTIVATED]);
    pair.talk().expect("read");
    pair.show(window, image);

    set(&mut pair, 300, 200).expect("it floats");
    assert_eq!(pair.session.size(window), Size::new(300, 200));
    assert_eq!(pair.session.pixels(window), Size::new(450, 300));
    pair.session.released(image).expect("held");
    assert_eq!(pair.show(window, image).size, Some((300, 200)));

    // Called tiled, as every window may be: it is the program's all the same.
    assert!(pair.session.states(window).tiled);
    // Another state, with the size the compositor gave last: the program's stays.
    pair.peer.configure(shown, (640, 400), &[]);
    pair.talk().expect("read");
    assert_eq!(pair.session.size(window), Size::new(300, 200));
    // The same size again, but said of a state whose size is the compositor's.
    pair.peer.configure(shown, (640, 400), &[FULLSCREEN]);
    pair.talk().expect("read");
    assert_eq!(pair.session.size(window), Size::new(640, 400));
    pair.peer.configure(shown, (0, 0), &[]);
    pair.talk().expect("read");
    assert_eq!(pair.session.size(window), Size::new(300, 200));
    // Maximised, and back with no size said: the program's again.
    pair.peer.configure(shown, (1000, 700), &[MAXIMIZED]);
    pair.talk().expect("read");
    assert_eq!(pair.session.size(window), Size::new(1000, 700));
    assert!(matches!(
        set(&mut pair, 300, 200),
        Err(RequestError::SizeHeld)
    ));
    pair.peer.configure(shown, (0, 0), &[]);
    pair.talk().expect("read");
    assert_eq!(pair.session.size(window), Size::new(300, 200));
    // Its user drags an edge: another size wins, and the last one said stays when the drag ends.
    for (size, state) in [((500, 350), RESIZING), ((300, 250), FULLSCREEN)] {
        pair.peer.configure(shown, size, &[state]);
        pair.talk().expect("read");
        let held = set(&mut pair, 300, 200);
        assert!(matches!(held, Err(RequestError::SizeHeld)));
        pair.peer.configure(shown, size, &[]);
        pair.talk().expect("read");
        let (width, height) = size;
        let size = Size::new(width.cast_unsigned(), height.cast_unsigned());
        assert_eq!(pair.session.size(window), size);
    }
}

#[test]
fn limits_bind_the_program_and_the_user() {
    let mut pair = Pair::whole().connected();
    let window = pair.window();
    let between = |least, most| Limits::Between(Size::new(least, least), Size::new(most, most));
    let mut limit = |limits| {
        let set = pair.session.set_limits(window, limits);
        pair.talk().expect("it lives");
        let fits = |side| pair.session.set_size(window, Size::new(side, side)).is_ok();
        let sides = [100, 200, 300, 400].map(fits);
        (set.is_ok(), sides, pair.peer.windows[0].limits)
    };
    let sent = |least, most| [(least, least), (most, most)];
    let (no, yes) = (false, true);
    assert_eq!(
        limit(between(200, 300)),
        (yes, [no, yes, yes, no], sent(200, 300))
    );
    // The new least is above the old most: the peer ends a client that crosses them on the way.
    assert_eq!(
        limit(between(400, 500)),
        (yes, [no, no, no, yes], sent(400, 500))
    );
    assert_eq!(
        limit(between(100, 200)),
        (yes, [yes, yes, no, no], sent(100, 200))
    );
    assert_eq!(
        limit(Limits::Fixed),
        (yes, [no, yes, no, no], sent(200, 200))
    );
    // Crossed, or of no size: refused, and the old ones stay.
    assert_eq!(
        limit(between(300, 200)),
        (no, [no, yes, no, no], sent(200, 200))
    );
    assert_eq!(limit(Limits::Free), (yes, [yes; 4], sent(0, 0)));
    let none = pair.session.set_size(window, Size::new(0, 5));
    assert!(matches!(none, Err(RequestError::BadSize)));
}

#[test]
fn a_resize_shows_another_part_of_the_same_image() {
    let mut pair = Pair::whole().connected();
    let window = pair.window();
    let [image] = pair.images();
    let part = |x, width, height| {
        let part = Some(Rect {
            x,
            y: 0,
            width,
            height,
        });
        FrameSpec { part, ..PLAIN }
    };
    // Shows `spec`, and answers how many bytes it took and what the peer made of it.
    let show = |pair: &mut Pair, spec| {
        let before = pair.sent.len();
        pair.session
            .frame(window, image, spec)
            .expect("ready")
            .commit();
        pair.talk().expect("shown");
        pair.session.released(image).expect("held");
        let frame = *pair.peer.frames.last().expect("a frame");
        (pair.sent.len() - before, frame.part, frame.size)
    };
    let in_256ths = |x, width, height| Some([x, 0, width, height].map(|n| n * 256));
    let (_, shown, size) = show(&mut pair, part(0, 320, 200));
    assert_eq!((shown, size), (in_256ths(0, 320, 200), Some((640, 400))));
    // The same part again takes no more than any frame.
    let (bytes, shown, _) = show(&mut pair, part(0, 320, 200));
    assert_eq!((bytes, shown), (108, in_256ths(0, 320, 200)));
    let resized = pair.peer.windows[0];
    pair.peer.configure(resized, (500, 300), &[]);
    pair.talk().expect("read");
    // `ack_configure`, `set_source` and `set_destination` go with it.
    let (bytes, shown, size) = show(&mut pair, part(140, 500, 300));
    assert_eq!(bytes, 108 + 12 + 24 + 16);
    assert_eq!((shown, size), (in_256ths(140, 500, 300), Some((500, 300))));
    let (bytes, shown, _) = show(&mut pair, PLAIN);
    assert_eq!((bytes, shown), (108 + 24, None));

    // What the compositor would end the connection for is refused here.
    for spec in [
        part(0, 0, 1),
        part(0, 641, 1),
        part(1, 640, 1),
        part(0, 1, 401),
        part(u32::MAX, 2, 1),
    ] {
        let refused = pair.session.frame(window, image, spec).map(drop);
        assert!(matches!(refused, Err(RequestError::BadPart)), "{spec:?}");
    }
    assert!(pair.session.offer().is_none());
}
