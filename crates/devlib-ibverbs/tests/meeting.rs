//! How the two processes of a hardware test meet, on this machine's loopback address alone:
//! two sides find each other and keep in step, and a side whose other never arrives gives up
//! within its limit. No device is opened.

mod common;

use std::net::TcpListener;
use std::panic::catch_unwind;
use std::time::{Duration, Instant};

use common::peer::{Peer, Side};

/// A port nothing listens on: one the system just gave out, and took back.
fn free_port() -> u16 {
    let probe = TcpListener::bind(("127.0.0.1", 0)).expect("a loopback port");
    probe.local_addr().expect("its address").port()
}

#[test]
fn two_sides_meet_and_keep_in_step() {
    let port = free_port();
    let patience = Duration::from_secs(10);
    let right = std::thread::spawn(move || {
        let mut peer = Peer::meet(Side::Right, "127.0.0.1", "127.0.0.1", port, patience);
        peer.hear(b'a');
        peer.tell(b'b');
        peer.swap([2_u8; 4])
    });
    let mut peer = Peer::meet(Side::Left, "127.0.0.1", "127.0.0.1", port, patience);
    peer.tell(b'a');
    peer.hear(b'b');
    assert_eq!(peer.swap([1_u8; 4]), [2; 4]);
    assert_eq!(right.join().expect("the right side"), [1; 4]);
}

#[test]
fn a_side_nobody_meets_gives_up_within_its_limit() {
    for side in [Side::Left, Side::Right] {
        let port = free_port();
        let start = Instant::now();
        let gave_up = catch_unwind(|| {
            Peer::meet(
                side,
                "127.0.0.1",
                "127.0.0.1",
                port,
                Duration::from_millis(300),
            );
        })
        .expect_err("nobody is there");
        let said = gave_up.downcast_ref::<String>().expect("the panic's text");
        assert!(said.contains("was not met within 300ms"), "{said}");
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{side:?} waited {:?}",
            start.elapsed()
        );
    }
}
