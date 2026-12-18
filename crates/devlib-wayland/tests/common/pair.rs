//! A session and its peer, joined by bytes alone.

use devlib_wayland::{
    Event, Fourcc, FrameSpec, ImageId, ImageSpec, Modifier, Plane, PollError, Refusal, Seat,
    Session, Size, Step, SurfaceId, WindowSpec,
};

use super::hands::LAYOUT;
use super::peer::{Frame, Peer, table};

/// A descriptor of the tests: the format table's file is `TABLE`.
pub type Fd = u32;
pub const TABLE: Fd = 7;
/// The keyboard layout's file.
pub const KEYMAP: Fd = 8;
pub const SIZE: Size = Size::new(640, 400);

/// A session and its peer, and how the bytes between them are cut.
pub struct Pair {
    pub session: Session<Fd, Fd>,
    pub peer: Peer<Fd>,
    /// The next cut's length.
    pub cut: Box<dyn FnMut() -> usize>,
    /// Every byte the session sent, and every event it told.
    pub sent: Vec<u8>,
    pub sent_fds: usize,
    pub told: Vec<Event>,
}

impl Pair {
    pub fn new(cut: impl FnMut() -> usize + 'static) -> Self {
        Self::with(Seat::None, cut)
    }

    /// One that asks for input.
    pub fn with(seat: Seat, cut: impl FnMut() -> usize + 'static) -> Self {
        let mut peer = Peer::new(|| TABLE);
        peer.hands.layout = Some(Box::new(|| KEYMAP));
        Self {
            session: Session::new(seat),
            peer,
            cut: Box::new(cut),
            sent: Vec::new(),
            sent_fds: 0,
            told: Vec::new(),
        }
    }

    pub fn whole() -> Self {
        Self::new(|| usize::MAX)
    }

    /// Carries what waits one way and the other until nothing does.
    pub fn talk(&mut self) -> Result<(), PollError> {
        loop {
            let mut quiet = true;
            while let Some(offer) = self.session.offer() {
                let count = (self.cut)().min(offer.bytes.len());
                self.sent_fds += offer.fds().len();
                let bytes = offer.bytes[..count].to_vec();
                self.sent.extend_from_slice(&bytes);
                self.session.sent(count);
                self.peer.read(&bytes);
                quiet = false;
            }
            assert_eq!(
                self.sent_fds,
                self.peer.fds_named.len(),
                "every descriptor went"
            );
            let (bytes, mut fds) = self.peer.take();
            let mut at = 0;
            while at < bytes.len() {
                let space = self.session.space();
                let count = (self.cut)().min(bytes.len() - at).min(space.len());
                space[..count].copy_from_slice(&bytes[at..at + count]);
                at += count;
                // Each comes no later than its message's first byte.
                let mut with = Vec::new();
                while fds.front().is_some_and(|(of, _)| *of < at) {
                    with.extend(fds.pop_front().map(|(_, fd)| fd));
                }
                self.session.received(count, with);
                self.step()?;
                quiet = false;
            }
            if quiet {
                return Ok(());
            }
        }
    }

    pub fn step(&mut self) -> Result<(), PollError> {
        let ended = loop {
            match self.session.step() {
                Ok(Step::Idle) => break Ok(()),
                Ok(Step::Table { fd, size }) => {
                    assert_eq!((fd, size as usize), (TABLE, table().len()));
                    self.session.table(&table());
                }
                Ok(Step::Keymap { fd, size }) => {
                    assert_eq!((fd, size as usize), (KEYMAP, LAYOUT.len()));
                    self.session.set_keymap(LAYOUT);
                }
                Err(end) => break Err(end),
            }
        };
        while let Some(event) = self.session.next_event() {
            self.told.push(event);
        }
        ended
    }

    pub fn connected(mut self) -> Self {
        self.talk().expect("a plain compositor");
        assert!(self.session.is_ready());
        self
    }

    pub fn window(&mut self) -> SurfaceId {
        let window = self
            .session
            .open(&WindowSpec::new("grid", "SPX options", SIZE), 1)
            .expect("room");
        self.talk().expect("it opens");
        window
    }

    pub fn images<const N: usize>(&mut self) -> [ImageId; N] {
        let images = [(); N].map(|()| self.import(SIZE).expect("room"));
        self.talk().expect("they are taken");
        images
    }

    pub fn import(&mut self, size: Size) -> Result<ImageId, Refusal> {
        self.session.import(&spec(size), [2].into_iter(), 3)
    }

    /// Shows a picture, whole, and answers what the peer made of it.
    pub fn show(&mut self, window: SurfaceId, image: ImageId) -> Frame {
        self.session
            .frame(window, image, FrameSpec::default())
            .expect("it can be shown")
            .commit();
        self.talk().expect("it is shown");
        *self.peer.frames.last().expect("a frame")
    }

    pub fn told(&mut self) -> Vec<Event> {
        self.step().expect("it lives");
        core::mem::take(&mut self.told)
    }
}

pub fn spec(size: Size) -> ImageSpec {
    let plane = Plane {
        offset: 0,
        pitch: size.width * 4,
    };
    ImageSpec {
        size,
        format: Fourcc::XRGB8888,
        modifier: Modifier::LINEAR,
        planes: [Some(plane), None, None, None],
    }
}
