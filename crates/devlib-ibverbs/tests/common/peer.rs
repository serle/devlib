//! The other process of a two-process test, over TCP: where the two sides meet and tell each
//! other how far they are. Every wait has a limit, the meeting included.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

/// Which end of the pair a process is: left listens, right connects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    /// The other end.
    pub fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// The connection to the other process.
pub struct Peer(TcpStream);

impl Peer {
    /// Left listens at `own`; right connects to `peer`. Each tries until the other is there
    /// or `patience` has passed, so a side whose other never arrives ends, and its owners
    /// drop.
    ///
    /// # Panics
    ///
    /// When the other side is not met within `patience`.
    pub fn meet(side: Side, own: &str, peer: &str, port: u16, patience: Duration) -> Self {
        let listener = (side == Side::Left).then(|| {
            let listener = TcpListener::bind((own, port)).expect("the port's address");
            listener
                .set_nonblocking(true)
                .expect("a listener that does not wait");
            listener
        });
        let start = Instant::now();
        let stream = loop {
            let tried = match &listener {
                Some(listener) => listener.accept().map(|(stream, _)| stream),
                None => TcpStream::connect((peer, port)),
            };
            match tried {
                Ok(stream) => break stream,
                // Nobody yet: a listener says it would block, a connection is refused.
                Err(_) if start.elapsed() < patience => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) => panic!(
                    "the {:?} side was not met within {patience:?}: {e}",
                    side.other()
                ),
            }
        };
        stream.set_nonblocking(false).expect("a stream that waits");
        stream.set_read_timeout(Some(patience)).expect("a timeout");
        stream.set_nodelay(true).expect("no delay");
        Self(stream)
    }

    /// Says this side reached `step`.
    pub fn tell(&mut self, step: u8) {
        self.0.write_all(&[step]).expect("the other side is there");
    }

    /// Waits until the other side says it reached `step`.
    pub fn hear(&mut self, step: u8) {
        let mut heard = [0];
        self.0
            .read_exact(&mut heard)
            .expect("the other side says how far it is");
        assert_eq!(
            char::from(heard[0]),
            char::from(step),
            "the two sides are out of step"
        );
    }

    /// Sends `own` and answers what the other side sent.
    pub fn swap<const N: usize>(&mut self, own: [u8; N]) -> [u8; N] {
        self.0.write_all(&own).expect("the other side is there");
        let mut theirs = [0; N];
        self.0
            .read_exact(&mut theirs)
            .expect("the other side's numbers");
        theirs
    }
}
