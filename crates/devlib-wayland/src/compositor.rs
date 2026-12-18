//! The connection: [`Compositor`].

use core::cell::RefCell;
use core::time::Duration;
use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use devlib::Counted;
use worldports::{
    AsDescriptor, Clock, DmaBuf, Env, FdOf, ForkGuard, ForkGuardOf, Fs, Net, Os, Syncobj,
    Timestamp, World,
};

use crate::error::{
    CreateError, DestroyError, NotEnded, PollError, Refusal, RequestError, WorldError,
};
use crate::event::Event;
use crate::formats::Formats;
use crate::image::Image;
use crate::input::{Cursor, Seat};
use crate::io::Io;
use crate::link::{Link, Shared};
use crate::session::Global;
use crate::types::ImageSpec;

/// How long a connect waits before it looks for the socket again.
const RETRY: Duration = Duration::from_millis(10);

/// How to connect.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompositorSpec {
    /// The input its windows are told of.
    pub seat: Seat,
    /// The render node to make timelines on (`/dev/dri/renderD128`); `None` for the one of the
    /// GPU the compositor draws with.
    pub node: Option<PathBuf>,
}

/// What a connection found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// Every global the compositor offers.
    pub globals: Vec<Global>,
    /// The clock its times are on, a `clockid_t`.
    pub clock: Option<u32>,
    /// The render node this side's timelines are made on.
    pub node: PathBuf,
}

/// What every handle on one connection shares. One thread's only.
pub(crate) struct Core<W: World> {
    pub(crate) link: Counted<Link<W>>,
    pub(crate) io: RefCell<Io<W>>,
    node: PathBuf,
    guard: ForkGuardOf<W>,
}

impl<W: World> Core<W> {
    pub(crate) fn is_forked(&self) -> bool {
        self.guard.is_forked()
    }

    /// Makes a timeline, and a descriptor of it to send.
    pub(crate) fn timeline(&self) -> Result<(Syncobj<FdOf<W>>, FdOf<W>), WorldError> {
        let os = self.link.w.os();
        let timeline = os
            .syncobj_create(&self.node, false)
            .map_err(WorldError::of("os.syncobj_create"))?;
        let export = os
            .syncobj_export(&timeline)
            .map_err(WorldError::of("os.syncobj_export"))?;
        Ok((timeline, export.into_descriptor()))
    }

    /// Runs `ask`, and sends what it wrote as far as the socket takes it; the rest goes at a
    /// later call.
    pub(crate) fn request(
        &self,
        ask: impl FnOnce(&mut Io<W>) -> Result<(), RequestError>,
    ) -> Result<(), RequestError> {
        if self.is_forked() {
            return Err(RequestError::Forked);
        }
        let io = &mut *self.io.borrow_mut();
        if io.deaf {
            return Err(RequestError::Broken);
        }
        ask(io)?;
        io.flush(&self.link)?;
        Ok(())
    }

    /// Looks, sleeping between looks, until `done` answers; `None` at the deadline. Events are
    /// kept for later.
    pub(crate) fn until<T>(
        &self,
        deadline: Timestamp,
        mut done: impl FnMut(&mut Io<W>) -> Option<T>,
    ) -> Result<Option<T>, PollError> {
        if self.is_forked() {
            return Err(PollError::Forked);
        }
        let io = &mut *self.io.borrow_mut();
        loop {
            let looked = io.look(&self.link);
            if let Some(answer) = done(io) {
                return Ok(Some(answer));
            }
            looked?;
            let wake = io
                .session
                .next_repeat()
                .map_or(deadline, |due| due.min(deadline));
            if !io.sleep(&self.link, wake)? && wake == deadline {
                return Ok(None);
            }
        }
    }
}

/// A connection to the user's compositor.
///
/// It belongs to one thread; a clone is another handle on the same connection. Every call takes
/// `&self`, and only the ones that end in `_by` wait.
///
/// ```compile_fail,E0277
/// fn away<W: worldports::World>(comp: devlib_wayland::Compositor<W>) {
///     std::thread::spawn(move || comp.poll());
/// }
/// ```
pub struct Compositor<W: World> {
    pub(crate) core: Rc<Core<W>>,
}

impl<W: World> Clone for Compositor<W> {
    fn clone(&self) -> Self {
        Self {
            core: Rc::clone(&self.core),
        }
    }
}

impl<W: World> core::fmt::Debug for Compositor<W> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Compositor")
            .field("node", &self.core.node)
            .finish_non_exhaustive()
    }
}

impl<W: World> Compositor<W> {
    /// Connects to the compositor `WAYLAND_DISPLAY` and `XDG_RUNTIME_DIR` name, finds what it
    /// offers, and binds what this crate speaks: `None` at `deadline`. A compositor that is not
    /// there yet is waited for.
    ///
    /// # Errors
    ///
    /// `NoAddress`; `NotOffered` for a protocol the compositor lacks, or has at a lower
    /// version; `NoRenderNode`; `Ended` where the connection ended meanwhile; `World`.
    pub fn connect_by(
        w: &W,
        spec: CompositorSpec,
        deadline: Timestamp,
    ) -> Result<Option<Self>, CreateError<CompositorSpec>> {
        Self::connect(w, &spec, deadline).map_err(|refusal| CreateError::new(spec, refusal))
    }

    fn connect(w: &W, spec: &CompositorSpec, deadline: Timestamp) -> Result<Option<Self>, Refusal> {
        // A world converts the compositor's times from its own first reading of the clock on.
        w.clock().now();
        let path = socket(w).ok_or(Refusal::NoAddress)?;
        let socket = loop {
            match w.net().unix_stream_connect(&path, &[]) {
                Ok(Some(socket)) => break socket,
                Ok(None) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::NotFound | ErrorKind::ConnectionRefused
                    ) => {}
                Err(error) => return Err(WorldError::of("net.unix_stream_connect")(error).into()),
            }
            let now = w.clock().now();
            if now >= deadline {
                return Ok(None);
            }
            w.clock().sleep_by(deadline.min(now + RETRY));
        };
        let link = Link {
            w: w.clone(),
            socket,
        };
        let mut io = Io::<W>::new(spec.seat);
        loop {
            let looked = io.look(&link);
            if let Some(refusal) = io.session.refusal() {
                return Err(refusal.into());
            }
            looked.map_err(Refusal::Ended)?;
            if io.session.is_ready() {
                break;
            }
            if !io.sleep(&link, deadline)? {
                return Ok(None);
            }
        }
        let node = match &spec.node {
            Some(node) => node.clone(),
            None => {
                let device = io.session.formats().map_or(0, Formats::device);
                render_node(w, device).ok_or(Refusal::NoRenderNode { device })?
            }
        };
        Ok(Some(Self {
            core: Rc::new(Core {
                guard: w.os().fork_guard(),
                link: Counted::new(link),
                io: RefCell::new(io),
                node,
            }),
        }))
    }

    /// What was found.
    #[must_use]
    pub fn facts(&self) -> Facts {
        let io = self.core.io.borrow();
        Facts {
            globals: io.session.globals().to_vec(),
            clock: io.session.clock(),
            node: self.core.node.clone(),
        }
    }

    /// The formats and modifiers the compositor takes now, and the GPU it draws with.
    ///
    /// # Panics
    ///
    /// Never: a connection is made once they have come.
    #[must_use]
    pub fn formats(&self) -> Formats {
        let io = self.core.io.borrow();
        io.session
            .formats()
            .cloned()
            .expect("a connection has its formats")
    }

    /// The next thing that happened; `None` where nothing has. It never waits.
    ///
    /// One receive, and one look at the timeline of each picture the compositor has.
    ///
    /// # Errors
    ///
    /// Why the connection has ended, after every event that came before, and then at every
    /// call; or `World`, after which the next call tries again.
    pub fn poll(&self) -> Result<Option<Event>, PollError> {
        if self.core.is_forked() {
            return Err(PollError::Forked);
        }
        let Core { link, io, .. } = &*self.core;
        let io = &mut *io.borrow_mut();
        if let Some(event) = io.next_event(&link.w) {
            return Ok(Some(event));
        }
        let looked = io.look(link);
        // What the user did comes last, so that a flood of it delays nothing.
        let event = io.next_event(&link.w);
        match event.or_else(|| io.session.next_input()) {
            Some(event) => Ok(Some(event)),
            None => looked.map(|()| None),
        }
    }

    /// The next thing that happened, sleeping until something does; `None` at `deadline`.
    ///
    /// # Errors
    ///
    /// As [`poll`](Self::poll).
    pub fn poll_by(&self, deadline: Timestamp) -> Result<Option<Event>, PollError> {
        let w = &self.core.link.w;
        self.core.until(deadline, |io| {
            io.next_event(w).or_else(|| io.session.next_input())
        })
    }

    /// Does all that [`poll`](Self::poll) does and hands out no event: for a layer that reads
    /// its images and windows, and leaves the events to its program.
    ///
    /// # Errors
    ///
    /// As [`poll`](Self::poll).
    pub fn look(&self) -> Result<(), PollError> {
        if self.core.is_forked() {
            return Err(PollError::Forked);
        }
        self.core.io.borrow_mut().look(&self.core.link)
    }

    /// The keyboard's layout, in the text form a layout library reads (xkb): what each key types.
    /// `None` until it has come, and where the connection asked for no keyboard.
    #[must_use]
    pub fn keymap(&self) -> Option<Arc<str>> {
        self.core.io.borrow().session.keymap().cloned()
    }

    /// Chooses the cursor over this connection's windows; [`Cursor::Default`] until then. Where
    /// the socket is full, a later poll sends it.
    ///
    /// # Errors
    ///
    /// `Broken`, `Forked`, `World`.
    pub fn set_cursor(&self, cursor: Cursor) -> Result<(), RequestError> {
        self.core.request(|io| {
            io.session.set_cursor(cursor);
            Ok(())
        })
    }

    /// Sends an image for the compositor to import: [`Event::Imported`] or
    /// [`Event::ImportRefused`] answers.
    ///
    /// # Errors
    ///
    /// The spec back: `BadSize`, `BadPlanes`, `FormatNotOffered`, `Full`, `Broken`, `Forked`,
    /// `World`.
    ///
    /// # Safety
    ///
    /// - The dma-buf's memory holds an image of `spec`'s size, format, modifier and planes.
    /// - From a [`show`](crate::Surface::show) of it until [`Image::is_free`] answers `true`,
    ///   nothing writes that memory but the drawing whose fence that frame waits for.
    pub unsafe fn import<F, K>(
        &self,
        buf: &DmaBuf<F, K>,
        spec: ImageSpec,
    ) -> Result<Image<W>, CreateError<ImageSpec>>
    where
        F: AsDescriptor<W::Os>,
    {
        self.send_image(buf.descriptor(), &spec)
            .map_err(|refusal| CreateError::new(spec, refusal))
    }

    /// [`import`](Self::import), waiting for the answer and for room to ask: `None` at
    /// `deadline`. No event tells of this image's import.
    ///
    /// # Errors
    ///
    /// As [`import`](Self::import) but for `Full`; `ImageRefused` where the compositor cannot
    /// use the image; `Ended`.
    ///
    /// # Safety
    ///
    /// As [`import`](Self::import).
    pub unsafe fn import_by<F, K>(
        &self,
        buf: &DmaBuf<F, K>,
        spec: ImageSpec,
        deadline: Timestamp,
    ) -> Result<Option<Image<W>>, CreateError<ImageSpec>>
    where
        F: AsDescriptor<W::Os>,
    {
        let sent = || self.send_image(buf.descriptor(), &spec);
        let answer = self.when_there_is_room(deadline, sent).and_then(|image| {
            let Some(image) = image else {
                return Ok(None);
            };
            let id = image.id();
            let taken = self
                .core
                .until(deadline, |io| {
                    let taken = io.session.is_imported(id)?;
                    io.session.take_answer(id);
                    Some(taken)
                })
                .map_err(Refusal::Ended)?;
            match taken {
                Some(true) => Ok(Some(image)),
                Some(false) => Err(Refusal::ImageRefused),
                None => Ok(None),
            }
        });
        answer.map_err(|refusal| CreateError::new(spec, refusal))
    }

    /// Asks again, as there is room, until `ask` is not refused for want of it.
    pub(crate) fn when_there_is_room<T>(
        &self,
        deadline: Timestamp,
        mut ask: impl FnMut() -> Result<T, Refusal>,
    ) -> Result<Option<T>, Refusal> {
        loop {
            match ask() {
                Err(Refusal::Full) => {}
                answer => return answer.map(Some),
            }
            // What waited is sent by the first look after the socket has room.
            let mut slept = false;
            let woken = self
                .core
                .until(deadline, |_| {
                    core::mem::replace(&mut slept, true).then_some(())
                })
                .map_err(Refusal::Ended)?;
            if woken.is_none() {
                return Ok(None);
            }
        }
    }

    fn send_image(
        &self,
        buf: &impl AsDescriptor<W::Os>,
        spec: &ImageSpec,
    ) -> Result<Image<W>, Refusal> {
        let core = &*self.core;
        if core.is_forked() {
            return Err(Refusal::Forked);
        }
        let os = core.link.w.os();
        let io = &mut *core.io.borrow_mut();
        if io.deaf {
            return Err(Refusal::Broken);
        }
        // The caller's descriptor may be gone before a full socket takes ours.
        let mut planes = Vec::with_capacity(spec.planes.len());
        for _ in spec.planes.iter().flatten() {
            let copy = os.dup_cloexec(buf);
            planes.push(copy.map_err(WorldError::of("os.dup_cloexec"))?);
        }
        let (releases, export) = core.timeline()?;
        let id = io.session.import(spec, planes.into_iter(), export)?;
        let shared = Arc::new(Shared::new(id, spec.size, releases));
        io.watch(Arc::clone(&shared));
        let image = Image {
            shared,
            link: core.link.clone(),
        };
        io.flush(&core.link)?;
        Ok(image)
    }

    /// Ends the connection, if nothing else counts it.
    ///
    /// # Errors
    ///
    /// The connection back: `Shared` while a clone, a window or an image lives, `Forked` in a
    /// process that did not connect.
    pub fn close(self) -> Result<(), DestroyError<Self>> {
        if self.core.is_forked() {
            return Err(DestroyError::new(self, NotEnded::Forked));
        }
        if Rc::strong_count(&self.core) > 1 || self.core.link.counts() > 1 {
            return Err(DestroyError::new(self, NotEnded::Shared));
        }
        Ok(())
    }
}

/// The socket the environment names.
fn socket<W: World>(w: &W) -> Option<PathBuf> {
    let set = |key: &str| w.env().var_os(key).filter(|value| !value.is_empty());
    let display = set("WAYLAND_DISPLAY").unwrap_or_else(|| OsString::from("wayland-0"));
    if Path::new(&display).is_absolute() {
        return Some(display.into());
    }
    Some(Path::new(&set("XDG_RUNTIME_DIR")?).join(display))
}

/// The socket of the compositor the environment names, whether or not one listens there: a line
/// for a status report. It opens nothing.
#[must_use]
pub fn status<W: World>(w: &W) -> Option<PathBuf> {
    socket(w)
}

/// The render node of the GPU one of whose nodes has device number `device`.
fn render_node<W: World>(w: &W, device: u64) -> Option<PathBuf> {
    // As glibc's `gnu_dev_major` and `gnu_dev_minor` take it apart.
    let major = (device >> 8) & 0xfff | (device >> 32) & 0xffff_f000;
    let minor = device & 0xff | (device >> 12) & 0xffff_ff00;
    let nodes = w
        .fs()
        .read_dir(format!("/sys/dev/char/{major}:{minor}/device/drm"))
        .ok()?;
    nodes.iter().find_map(|node| {
        let name = node.name.to_str()?;
        name.starts_with("renderD")
            .then(|| Path::new("/dev/dri").join(name))
    })
}
