//! One connection's I/O: it carries the session's bytes over the world's socket, and watches
//! the timelines, on which a release is no message but a counter in the kernel.

use std::io::ErrorKind;
use std::sync::Arc;

use worldports::{
    AsDescriptor, Clock, EventfdFlags, FdOf, FdsTruncated, Fs, Interest, MapFlags, Mapping, Net,
    Os, PollEntry, Prot, ReceivedFdOf, Syncobj, Timestamp, World,
};

use crate::error::{PollError, WorldError};
use crate::event::Event;
use crate::input::Seat;
use crate::link::{Link, Shared, Standing};
use crate::session::{FDS_PER_CALL, Held, Session, Step};
use crate::types::SurfaceId;
use crate::wire::Malformed;

/// The largest file taken: the format table, or a keyboard's layout.
const FILE: usize = 1024 * 1024;
/// The clock a world converts: `CLOCK_MONOTONIC`.
const MONOTONIC: u32 = 1;

/// A window's timeline.
pub(crate) struct Acquires<W: World> {
    pub(crate) surface: SurfaceId,
    /// Where the program's GPU, or a frame that is ready, raises a point for each frame.
    pub(crate) timeline: Syncobj<FdOf<W>>,
    /// The highest point seen raised.
    raised: u64,
}

impl<W: World> Acquires<W> {
    pub(crate) const fn new(surface: SurfaceId, timeline: Syncobj<FdOf<W>>) -> Self {
        Self {
            surface,
            timeline,
            raised: 0,
        }
    }
}

/// An image as the polling thread knows it.
struct Watched<W: World> {
    image: Arc<Shared<W>>,
    armed: Armed,
}

/// The points of one image a sleep was armed for: each is armed once, because the kernel keeps an
/// arming until its point is raised.
#[derive(Debug, Default)]
struct Armed {
    /// The last point of the image's own timeline.
    release: u64,
    /// The release point of the last showing whose drawing was armed for. The drawing's own point
    /// is the window's, and another window's may be a lower one.
    drawing_of: u64,
}

impl Armed {
    /// Whether a sleep is still to be armed for the showing's release.
    const fn lacks_release(&self, held: &Held) -> bool {
        self.release < held.release
    }

    /// Whether a sleep is still to be armed for the end of the showing's drawing.
    const fn lacks_drawing(&self, held: &Held) -> bool {
        self.drawing_of < held.release
    }
}

/// A connection's mutable side; its thread's only.
pub(crate) struct Io<W: World> {
    pub(crate) session: Session<ReceivedFdOf<W>, FdOf<W>>,
    pub(crate) windows: Vec<Acquires<W>>,
    images: Vec<Watched<W>>,
    /// What one receive puts its descriptors in: never grown.
    fds: Vec<ReceivedFdOf<W>>,
    /// Counts raised points while a poll sleeps; made at the first sleep.
    bell: Option<FdOf<W>>,
    /// A send failed for good. The reason may still be among what can be received.
    pub(crate) deaf: bool,
}

/// Names `call` beside its refusal.
fn told<T>(call: &'static str, answer: std::io::Result<T>) -> Result<T, WorldError> {
    answer.map_err(WorldError::of(call))
}

impl<W: World> Io<W> {
    pub(crate) fn new(seat: Seat) -> Self {
        Self {
            session: Session::new(seat),
            windows: Vec::new(),
            images: Vec::new(),
            fds: Vec::with_capacity(FDS_PER_CALL),
            bell: None,
            deaf: false,
        }
    }

    pub(crate) fn watch(&mut self, image: Arc<Shared<W>>) {
        self.images.push(Watched {
            image,
            armed: Armed::default(),
        });
    }

    /// Hands out the oldest unread event, but for input.
    pub(crate) fn next_event(&mut self, w: &W) -> Option<Event> {
        let mut event = self.session.next_event()?;
        if let Event::Presented { at, at_raw, .. } = &mut event
            && self.session.clock() == Some(MONOTONIC)
        {
            *at = w.clock().at_monotonic(*at_raw);
        }
        Some(event)
    }

    /// Sends what waits, as far as the socket takes it.
    pub(crate) fn flush(&mut self, link: &Link<W>) -> Result<(), WorldError> {
        while !self.deaf
            && let Some(offer) = self.session.offer()
        {
            // A frame has no descriptor, and its send allocates nothing.
            let (call, sent) = if offer.fds().len() == 0 {
                ("net.send", link.w.net().send(&link.socket, offer.bytes))
            } else {
                let fds: Vec<&(dyn AsDescriptor<W::Net> + Sync)> = offer
                    .fds()
                    .map(|fd| fd as &(dyn AsDescriptor<W::Net> + Sync))
                    .collect();
                let send = link
                    .w
                    .net()
                    .unix_stream_send_fds(&link.socket, &fds, offer.bytes);
                ("net.unix_stream_send_fds", send)
            };
            match sent {
                Ok(Some(bytes)) => self.session.sent(bytes),
                Ok(None) => break,
                Err(error) if is_hang_up(error.kind()) => self.deaf = true,
                Err(error) => return Err(WorldError::of(call)(error)),
            }
        }
        Ok(())
    }

    /// Receives once, reads it, answers it, and looks at every held picture's points.
    pub(crate) fn look(&mut self, link: &Link<W>) -> Result<(), PollError> {
        if !self.session.is_over() {
            self.receive(link)?;
        }
        let read = self.read(link);
        // Before an end is told, and at every look after one, a last look at the points: a
        // release may have been raised just before.
        let seen = self.look_at_points(link);
        read?;
        seen?;
        Ok(self.flush(link)?)
    }

    fn receive(&mut self, link: &Link<W>) -> Result<(), PollError> {
        let space = self.session.space();
        let came = link
            .w
            .net()
            .unix_stream_recv_fds(&link.socket, space, &mut self.fds);
        match came {
            Ok(Some(0)) => self.session.ended(PollError::Closed),
            Ok(Some(bytes)) => self.session.received(bytes, self.fds.drain(..)),
            Ok(None) => {}
            Err(error) if is_hang_up(error.kind()) => self.session.ended(PollError::Closed),
            Err(error) if truncated::<W>(&error) => {
                let why = Malformed("more descriptors at once than any message has");
                self.session.ended(why.into());
            }
            Err(error) => {
                return Err(WorldError::of("net.unix_stream_recv_fds")(error).into());
            }
        }
        Ok(())
    }

    /// Reads every whole message that came.
    fn read(&mut self, link: &Link<W>) -> Result<(), PollError> {
        let ended = loop {
            let (file, take): (_, fn(&mut Session<_, _>, &[u8])) = match self.session.step() {
                Ok(Step::Idle) => break Ok(()),
                Ok(Step::Table { fd, size }) => (contents(&link.w, &fd, size), Session::table),
                Ok(Step::Keymap { fd, size }) => {
                    (contents(&link.w, &fd, size), Session::set_keymap)
                }
                // What was read before the end still counts below.
                Err(end) => break Err(end),
            };
            match file {
                Ok(bytes) => take(&mut self.session, &bytes),
                // Without it nothing after it can be read.
                Err(why) => self.session.ended(why),
            }
        };
        if ended.is_ok() && self.session.holds_key() {
            self.session.tick(link.w.clock().now());
        }
        let Self {
            session, images, ..
        } = self;
        images.retain(|Watched { image, .. }| {
            if image.is_dropped() {
                session.drop_image(image.id);
                return session.has_image(image.id);
            }
            if image.standing() == Standing::Importing
                && let Some(taken) = session.is_imported(image.id)
            {
                image.stand(if taken {
                    Standing::Free
                } else {
                    Standing::Refused
                });
            }
            true
        });
        self.windows
            .retain(|window| !self.session.is_closed(window.surface));
        ended
    }

    /// Takes back every picture whose two points are raised.
    fn look_at_points(&mut self, link: &Link<W>) -> Result<(), WorldError> {
        for Watched { image, .. } in &self.images {
            let Some(held) = self.session.held_of(image.id) else {
                continue;
            };
            let query = |of| told("os.syncobj_query", link.w.os().syncobj_query(of));
            if query(&image.releases)? < held.release {
                continue;
            }
            let Some(window) = self.windows.iter_mut().find(|w| w.surface == held.surface) else {
                continue;
            };
            if window.raised < held.acquire {
                window.raised = query(&window.timeline)?;
            }
            if window.raised >= held.acquire && self.session.released(image.id).is_ok() {
                image.stand(Standing::Free);
            }
        }
        Ok(())
    }

    /// Sleeps until something came, a held picture's next point is raised, a full socket has
    /// room, or `deadline`: `false` then.
    pub(crate) fn sleep(
        &mut self,
        link: &Link<W>,
        deadline: Timestamp,
    ) -> Result<bool, WorldError> {
        let os = link.w.os();
        let bell = match &self.bell {
            Some(bell) => bell,
            None => {
                let bell = told("os.eventfd", os.eventfd(0, EventfdFlags::empty()))?;
                self.bell.insert(bell)
            }
        };
        for Watched { image, armed } in &mut self.images {
            let Some(held) = self.session.held_of(image.id) else {
                continue;
            };
            let arm = |timeline, point| {
                let armed = os.syncobj_eventfd(timeline, point, bell);
                told("os.syncobj_eventfd", armed)
            };
            // The release first; the drawing's own point once that alone is missing.
            if armed.lacks_release(&held) {
                arm(&image.releases, held.release)?;
                armed.release = held.release;
            } else if armed.lacks_drawing(&held)
                && let Some(window) = self.windows.iter().find(|w| w.surface == held.surface)
                && told("os.syncobj_query", os.syncobj_query(&image.releases))? >= held.release
            {
                arm(&window.timeline, held.acquire)?;
                armed.drawing_of = held.release;
            }
        }
        let writes = !self.deaf && self.session.offer().is_some();
        let socket = if writes {
            Interest::READABLE | Interest::WRITABLE
        } else {
            Interest::READABLE
        };
        let mut waited = [
            PollEntry::<W::Os>::new(&link.socket, socket),
            PollEntry::new(bell, Interest::READABLE),
        ];
        match os.poll_by(&mut waited, deadline) {
            Ok(None) => return Ok(false),
            Ok(Some(_)) => {}
            // A signal: look again.
            Err(error) if error.kind() == ErrorKind::Interrupted => return Ok(true),
            Err(error) => return Err(WorldError::of("os.poll_by")(error)),
        }
        told("os.eventfd_read", os.eventfd_read(bell))?;
        Ok(true)
    }
}

/// The other side is gone.
fn is_hang_up(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::ConnectionReset | ErrorKind::BrokenPipe | ErrorKind::NotConnected
    )
}

fn truncated<W: World>(error: &std::io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.is::<FdsTruncated<ReceivedFdOf<W>>>())
}

/// Copies what a file holds out of it. The protocol wants it mapped, and privately.
fn contents<W: World>(w: &W, file: &ReceivedFdOf<W>, size: u32) -> Result<Vec<u8>, PollError> {
    let len = usize::try_from(size).unwrap_or(usize::MAX);
    if len == 0 || len > FILE {
        return Err(Malformed("a file of no size it can have").into());
    }
    let there = told("fs.fstat", w.fs().fstat(file))?.len;
    if there < u64::from(size) {
        return Err(Malformed("a file shorter than it is said to be").into());
    }
    let map = w
        .os()
        .mmap_file(file, 0, len, Prot::READ, MapFlags::PRIVATE);
    let map = told("os.mmap_file", map)?;
    let mut bytes = vec![0u8; len];
    // SAFETY: the mapping is `len` bytes at least, readable, and within the file, whose size was
    // read above; the protocol forbids changing the file once it was sent. `bytes` is `len`
    // bytes of this function's own. A compositor that cuts the file short between the two would
    // end this process with a signal, as it would any client's.
    unsafe { map.as_ptr().copy_to_nonoverlapping(bytes.as_mut_ptr(), len) };
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::{Armed, Held};
    use crate::types::{FrameId, ImageId, SurfaceId};

    #[test]
    fn a_drawing_for_another_window_is_armed_though_its_point_is_lower() {
        let shown = |surface, release, acquire| Held {
            image: ImageId(1),
            surface: SurfaceId(surface),
            frame: FrameId(1),
            release,
            acquire,
        };
        let mut armed = Armed::default();
        let first = shown(1, 1, 500);
        assert!(armed.lacks_release(&first) && armed.lacks_drawing(&first));
        armed.release = first.release;
        armed.drawing_of = first.release;
        assert!(!armed.lacks_release(&first) && !armed.lacks_drawing(&first));
        let second = shown(2, 2, 3);
        assert!(armed.lacks_release(&second) && armed.lacks_drawing(&second));
    }
}
