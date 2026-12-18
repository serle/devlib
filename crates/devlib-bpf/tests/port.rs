//! The family on a real network port: a program attached by the port's own driver, what the
//! driver says it can do, how long the attach and the detach take, and nothing left behind.
//!
//! Behind `test_hw`: **an attach disturbs the port.** Its driver may rebuild its receive
//! rings, and the link may drop for a moment, so the port must be one nothing else uses. The
//! run needs the right to load and attach programs (`CAP_BPF`, `CAP_NET_ADMIN`), and
//! `DEVLIB_PORT_IF`, the port's name. Without the variable the test says it is skipped.
//!
//! It moves no frame: `steer.rs` does, on a veth pair. What is left for a port is in the
//! comment at the end of this file.

#![cfg(feature = "test_hw")]

mod common;

use std::io::Write as _;
use std::time::Instant;

use common::{STEER, bpf, ifindex, listen, warnings};
use devlib::test_util::absent;
use devlib_bpf::{Link, LinkSpec, Object, ObjectSpec, abi, attached};
use worldports_host::Host;

#[test]
fn a_program_attaches_to_a_real_port_in_native_mode_and_detaches() {
    let Ok(name) = std::env::var("DEVLIB_PORT_IF") else {
        return absent("DEVLIB_PORT_IF is not set: no port to attach to");
    };
    let port = ifindex(&name);
    let Some(b) = bpf(&Host) else { return };
    listen(&b);
    let before = attached(&b, port).expect("asked");
    assert!(!before.any(), "the port already has a program: {before:?}");
    assert_ne!(
        before.features & abi::NETDEV_XDP_ACT_BASIC,
        0,
        "the port's driver runs XDP programs: {before:?}"
    );

    let spec = ObjectSpec {
        bytes: STEER,
        name: Some(c"steer"),
        sizes: &[],
        log: None,
    };
    // SAFETY: a committed fixture.
    let object = unsafe { Object::new(&b, spec) }.expect("loaded");
    assert_eq!(warnings(), [""; 0], "libbpf warned at the load");
    // `pass` changes nothing a frame does, whatever arrives while it is attached.
    let pass = object.program(&b, c"pass").expect("the program");
    let spec = LinkSpec {
        program: pass,
        ifindex: port,
    };
    let started = Instant::now();
    // SAFETY: the port is the one this run was given.
    let link = unsafe { Link::new(&b, spec) }.expect("attached");
    let attach = started.elapsed();
    let state = attached(&b, port).expect("asked");
    assert!(state.is_native(), "a real port's driver runs it: {state:?}");
    assert_ne!(state.driver_program, 0);
    let started = Instant::now();
    link.detach().expect("detached");
    let detach = started.elapsed();
    assert!(!attached(&b, port).expect("asked").any());
    let _ = writeln!(
        std::io::stderr(),
        "port: {name}: attach {attach:?}, detach {detach:?}, features {:#x}, zero-copy {}, \
         zero-copy segments {}",
        state.features,
        state.zero_copy(),
        state.zero_copy_segments
    );
}

// Not run here, and waiting for a pair of cabled ports:
// - frames steered on a real port: one socket per receive queue, or the port's flow rules
//   set to send the test's frames to one queue;
// - a zero-copy socket of `worldports` in the socket map, where `zero_copy()` says the
//   driver has it;
// - the link's carrier after an attach: how long until frames flow again.
