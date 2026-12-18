//! Against the compositor of the running session, and quietly: no window is opened, nothing
//! takes the focus, and the connection is gone at the end.

use std::time::Duration;

use devlib::test_util::absent;
use devlib_wayland::wire::Kind;
use devlib_wayland::{Compositor, CompositorSpec, Fourcc, Modifier, Seat};
use worldports::{Clock, World};
use worldports_host::Host;

#[test]
fn the_running_compositor_offers_what_is_spoken_here() {
    let Some(socket) = devlib_wayland::status(&Host) else {
        return absent("a compositor's socket in the environment");
    };
    if !socket.exists() {
        return absent(&format!("a compositor at {}", socket.display()));
    }
    let start = Host.clock().now();
    let soon = start + Duration::from_secs(5);
    // Bound with the rest: without a window no key and no movement comes.
    let spec = CompositorSpec {
        seat: Seat::KeyboardAndPointer,
        ..CompositorSpec::default()
    };
    let comp = Compositor::connect_by(&Host, spec, soon)
        .expect("a current compositor")
        .expect("in time");
    let took = Host.clock().now() - start;
    let facts = comp.facts();
    println!(
        "{} in {took:?}: {} globals",
        socket.display(),
        facts.globals.len()
    );
    println!(
        "timelines on {}, clock {:?}",
        facts.node.display(),
        facts.clock
    );
    assert_eq!(facts.clock, Some(1), "the clock the world converts");
    for kind in Kind::ALL.iter().map(|kind| kind.interface()) {
        if let Some(global) = facts.globals.iter().find(|g| *g.interface == *kind.name) {
            assert!(global.version >= kind.version, "{}", kind.name);
            println!(
                "  {} {}, spoken at {}",
                kind.name, global.version, kind.version
            );
        }
    }
    let formats = comp.formats();
    println!(
        "{} pairs, device {:#x}",
        formats.pairs().len(),
        formats.device()
    );
    let modifiers: Vec<_> = formats.modifiers(Fourcc::XRGB8888).collect();
    println!("{:?}: {modifiers:?}", Fourcc::XRGB8888);
    assert!(modifiers.contains(&Modifier::LINEAR));
    let keymap = loop {
        if let Some(keymap) = comp.keymap() {
            break keymap;
        }
        assert!(Host.clock().now() < soon, "a keyboard's layout");
        let pause = Host.clock().now() + Duration::from_millis(1);
        assert_eq!(comp.poll_by(pause).expect("it lives"), None);
    };
    println!("a keyboard layout of {} bytes", keymap.len());
    assert!(keymap.starts_with("xkb_keymap"));
    let event = comp.poll().expect("it lives");
    assert_eq!(event, None, "nothing was asked for");
    comp.close().expect("nothing counts it");
}
