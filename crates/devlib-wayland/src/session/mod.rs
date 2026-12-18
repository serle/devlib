//! The client's side of the protocol with no I/O: [`Session`].

mod buffers;
mod frames;
mod images;
mod input;
mod objects;
mod windows;

use std::collections::VecDeque;
use std::sync::Arc;

use core::time::Duration;

use crate::error::{NotOffered, PollError};
use crate::event::Event;
use crate::formats::{Arriving, Formats};
use crate::input::Seat;
use crate::types::{ImageId, SurfaceId};
use crate::wire::{
    Bound, Interface, Kind, Malformed, NewId, ObjectId, Wire, wl_callback, wl_display, wl_registry,
    wp_fractional_scale_v1, wp_presentation, wp_presentation_feedback, xdg_surface, xdg_toplevel,
    xdg_wm_base, zwp_linux_buffer_params_v1, zwp_linux_dmabuf_feedback_v1, zwp_linux_dmabuf_v1,
    zxdg_toplevel_decoration_v1,
};

pub use buffers::{FDS_PER_CALL, Offer};
use buffers::{Incoming, Outgoing};
pub use frames::PreparedFrame;
pub use images::Held;
use images::Image;
use input::Input;
use objects::{Object, Objects};
use windows::Surface;

/// How many unread `Released`, `Presented` and `Skipped` are kept.
const NEWS: usize = 64;

/// The globals a connection that asks for a pointer binds besides, or for a keyboard the first.
const HANDS: [(Kind, Object); 2] = [
    (Kind::wl_seat, Object::Seat),
    (Kind::wp_cursor_shape_manager_v1, Object::CursorShapes),
];

/// The globals every connection binds, each at its declared version.
const NEEDED: [(Kind, Object); 8] = [
    (Kind::wl_compositor, Object::Compositor),
    (Kind::xdg_wm_base, Object::WmBase),
    (Kind::zwp_linux_dmabuf_v1, Object::Dmabuf),
    (Kind::wp_linux_drm_syncobj_manager_v1, Object::Syncobj),
    (Kind::wp_presentation, Object::Presentation),
    (Kind::zxdg_decoration_manager_v1, Object::Decorations),
    (Kind::wp_viewporter, Object::Viewporter),
    (Kind::wp_fractional_scale_manager_v1, Object::Scales),
];

/// A global the compositor offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Global {
    /// Its interface.
    pub interface: Box<str>,
    /// The highest version it offers.
    pub version: u32,
    /// The number it goes by in the list.
    name: u32,
}

/// The numbers of the globals this side bound.
#[derive(Clone, Copy, Debug)]
struct Globals {
    compositor: ObjectId,
    wm_base: ObjectId,
    dmabuf: ObjectId,
    syncobj: ObjectId,
    presentation: ObjectId,
    decorations: ObjectId,
    viewporter: ObjectId,
    scales: ObjectId,
}

/// How far connecting has come.
#[derive(Debug)]
enum Stage {
    /// The compositor lists what it offers.
    Listing,
    /// What is needed is bound, and what the compositor says of it is on its way.
    Binding(Globals),
    /// Windows can be opened and images imported.
    Ready(Globals),
    /// Something needed is not offered.
    Refused(NotOffered),
}

/// What [`Session::step`] stopped for.
#[derive(Debug)]
pub enum Step<I> {
    /// Nothing whole is left to read.
    Idle,
    /// The table of formats came, a file of `size` bytes: read it and pass it to
    /// [`Session::table`] before the next step.
    Table {
        /// The file.
        fd: I,
        /// Its size in bytes.
        size: u32,
    },
    /// The keyboard's layout came, a file of `size` bytes: read it, through a private mapping,
    /// and pass it to [`Session::set_keymap`].
    Keymap {
        /// The file.
        fd: I,
        /// Its size in bytes.
        size: u32,
    },
}

/// One connection's client side, sans-IO: it reads bytes and descriptors the caller received,
/// and says what to send.
///
/// It makes no system call and reads no clock. `I` is a received descriptor, `O` one to send.
/// `Compositor` drives one over a world's socket; a program
/// with an I/O loop of its own (over `io_uring`, say) drives one itself:
///
/// ```text
/// loop {
///     receive into session.space(); session.received(bytes, fds)
///     loop { match session.step()? { Step::Table { .. } => session.table(the file's bytes), .. } }
///     if session.holds_key() { session.tick(now) }
///     for each session.held(): when its release point and its acquire point have been raised,
///                              session.released(image)
///     while let Some(event) = session.next_event() { .. }
///     if let Some(event) = session.next_input() { .. }
///     send session.offer(); session.sent(bytes)
/// }
/// ```
#[derive(Debug)]
pub struct Session<I, O> {
    incoming: Incoming<I>,
    out: Outgoing<O>,
    objects: Objects,
    registry: ObjectId,
    listed: Vec<Global>,
    stage: Stage,
    clock: Option<u32>,
    arriving: Arriving,
    formats: Option<Formats>,
    surfaces: Vec<Surface>,
    images: Vec<Image>,
    input: Input,
    /// The last number given to a window or an image.
    last_id: u32,
    news: VecDeque<Event>,
    /// The newest question "are you alive?" not answered yet.
    ping: Option<u32>,
    /// Something was refused for want of room, and the program is to be told when there is some.
    refused_for_room: bool,
    formats_changed: bool,
    end: Option<PollError>,
}

impl<I, O> Default for Session<I, O> {
    fn default() -> Self {
        Self::new(Seat::None)
    }
}

impl<I, O> Session<I, O> {
    /// A new connection's, with the input of `seat`: what it sends first asks the compositor for
    /// its list of globals.
    #[must_use]
    pub fn new(seat: Seat) -> Self {
        let mut objects = Objects::new();
        let registry = objects.add(Object::Registry);
        let listed = objects.add(Object::Sync);
        let mut out = Outgoing::new();
        for request in [
            wl_display::Request::get_registry {
                registry: NewId(registry),
            },
            wl_display::Request::sync {
                callback: NewId(listed),
            },
        ] {
            out.write(ObjectId::DISPLAY, &request);
        }
        Self {
            incoming: Incoming::new(),
            out,
            objects,
            registry,
            listed: Vec::new(),
            stage: Stage::Listing,
            clock: None,
            arriving: Arriving::default(),
            formats: None,
            surfaces: Vec::new(),
            images: Vec::new(),
            input: Input::new(seat),
            last_id: 0,
            news: VecDeque::with_capacity(NEWS),
            ping: None,
            refused_for_room: false,
            formats_changed: false,
            end: None,
        }
    }

    // ---------------------------------------------------------------- connecting

    /// Whether the list of globals has come, all that is needed is bound, and the formats and
    /// the clock are known.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        matches!(self.stage, Stage::Ready(_))
    }

    /// What the compositor does not offer, once its list has come.
    #[must_use]
    pub fn refusal(&self) -> Option<NotOffered> {
        match self.stage {
            Stage::Refused(what) => Some(what),
            _ => None,
        }
    }

    /// Every global it offers, in its order.
    #[must_use]
    pub fn globals(&self) -> &[Global] {
        &self.listed
    }

    /// The clock its times are on, a `clockid_t`.
    #[must_use]
    pub fn clock(&self) -> Option<u32> {
        self.clock
    }

    /// The formats it takes; `None` until they have come.
    #[must_use]
    pub fn formats(&self) -> Option<&Formats> {
        self.formats.as_ref()
    }

    // ---------------------------------------------------------------- bytes in

    /// Where to receive the next bytes; never empty once [`step`](Self::step) is idle.
    pub fn space(&mut self) -> &mut [u8] {
        self.incoming.space()
    }

    /// `bytes` came into [`space`](Self::space), with `fds`. Each receive must have room for
    /// [`FDS_PER_CALL`] descriptors, also where none is expected: the kernel drops what has no
    /// room.
    pub fn received(&mut self, bytes: usize, fds: impl IntoIterator<Item = I>) {
        if let Err(malformed) = self.incoming.came(bytes, fds) {
            self.fail(malformed.into());
        }
    }

    /// The connection has ended, and nothing more will come: with `Closed`, what came before is
    /// still read, and an error of the compositor's among it is the reason told.
    pub fn ended(&mut self, why: PollError) {
        self.fail(why);
    }

    /// Reads every whole message that came, up to one that needs the caller.
    ///
    /// # Errors
    ///
    /// Why the connection has ended, then and at every later call. What came before the end is
    /// still in [`next_event`](Self::next_event).
    pub fn step(&mut self) -> Result<Step<I>, PollError> {
        loop {
            // The reason for an end seen while sending may still be among what came.
            if let Some(end) = &self.end
                && !matches!(end, PollError::Closed)
            {
                return Err(end.clone());
            }
            match self.message() {
                Ok(Some(step @ (Step::Table { .. } | Step::Keymap { .. }))) => return Ok(step),
                Ok(Some(Step::Idle)) => {}
                Ok(None) => break,
                Err(end) => {
                    self.end = None;
                    self.fail(end);
                }
            }
        }
        self.settle();
        match &self.end {
            Some(end) => Err(end.clone()),
            None => Ok(Step::Idle),
        }
    }

    /// The bytes of the file of [`Step::Table`].
    pub fn table(&mut self, bytes: &[u8]) {
        if let Err(malformed) = self.arriving.table(bytes) {
            self.fail(malformed.into());
        }
    }

    /// Whether the connection has ended.
    #[must_use]
    pub fn is_over(&self) -> bool {
        self.end.is_some()
    }

    /// Ends the connection; the first reason stands.
    fn fail(&mut self, why: PollError) {
        if !matches!(why, PollError::Closed) {
            self.incoming.close();
        }
        self.out.close();
        self.end.get_or_insert(why);
    }

    // ---------------------------------------------------------------- bytes out

    /// What to send next; `None` while nothing waits. Nothing else is asked of the session
    /// between this and [`sent`](Self::sent).
    pub fn offer(&mut self) -> Option<Offer<'_, O>> {
        self.out.offer()
    }

    /// The first `bytes` of the last offer have gone, and with them all its descriptors.
    pub fn sent(&mut self, bytes: usize) {
        self.out.gone(bytes);
        self.settle();
    }

    /// Whether `bytes`, `fds` descriptors and `objects` new numbers fit; where they do not, the
    /// program is told when there is room again.
    fn has_room(&mut self, bytes: usize, fds: usize, objects: usize) -> bool {
        let fits = self.out.has_room(bytes, fds) && self.objects.free() >= objects;
        self.refused_for_room |= !fits;
        fits
    }

    /// Sends what was put off for want of room: an answer to the compositor's question, the
    /// objects of images that were dropped, and windows being closed.
    fn settle(&mut self) {
        if self.end.is_some() {
            return;
        }
        if let (Some(serial), Stage::Ready(Globals { wm_base, .. })) = (self.ping, &self.stage)
            && self.out.has_room(12, 0)
        {
            self.out
                .write(*wm_base, &xdg_wm_base::Request::pong { serial });
            self.ping = None;
        }
        self.settle_images();
        self.settle_windows();
        self.settle_input();
    }

    // ---------------------------------------------------------------- events

    /// The oldest of what happened and was not read yet, but for what the user did:
    /// [`next_input`](Self::next_input) has that.
    pub fn next_event(&mut self) -> Option<Event> {
        if core::mem::take(&mut self.formats_changed) {
            return Some(Event::FormatsChanged);
        }
        // Half the buffers: a program that is told at the first free byte would be refused again.
        if self.refused_for_room && self.out.is_empty() && self.objects.free() >= objects::OURS / 2
        {
            self.refused_for_room = false;
            return Some(Event::Room);
        }
        self.images
            .iter_mut()
            .find_map(Image::next_event)
            .or_else(|| self.surfaces.iter_mut().find_map(Surface::next_event))
            .or_else(|| self.news.pop_front())
            .or_else(|| self.closed_window())
    }

    fn tell(&mut self, news: Event) {
        if self.news.len() == NEWS {
            self.news.pop_front();
        }
        self.news.push_back(news);
    }

    fn globals_bound(&self) -> Option<Globals> {
        match self.stage {
            Stage::Binding(globals) | Stage::Ready(globals) => Some(globals),
            _ => None,
        }
    }

    fn next_id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id
    }

    /// Reads one message; `None` until one has wholly come.
    fn message(&mut self) -> Result<Option<Step<I>>, PollError> {
        let Some((header, body)) = self.incoming.next()? else {
            return Ok(None);
        };
        let entry = self
            .objects
            .get(header.object)
            .ok_or(Malformed("a message about an object that is not there"))?;
        let declared = entry.kind().interface();
        let event = declared
            .events
            .get(usize::from(header.opcode))
            .ok_or(Malformed("a message its interface does not have"))?;
        let mut fd = None;
        for _ in 0..event.fds() {
            fd = Some(self.incoming.fd()?);
        }
        // A late message about a destroyed object: its descriptor is taken and closed.
        if entry.ended {
            return Ok(Some(Step::Idle));
        }
        let body = self.incoming.body(body);
        let op = header.opcode;
        match entry.object {
            Object::Display => {
                let event = read(op, body)?;
                self.display(event)?;
            }
            Object::Registry => {
                let event = read(op, body)?;
                self.listing(event)?;
            }
            Object::Sync => {
                let wl_callback::Event::done { .. } = read(op, body)?;
                self.objects.end(header.object);
                self.round_trip_done()?;
            }
            Object::Presentation => {
                let wp_presentation::Event::clock_id { clk_id } = read(op, body)?;
                self.clock = Some(clk_id);
            }
            Object::WmBase => {
                let xdg_wm_base::Event::ping { serial } = read(op, body)?;
                self.ping = Some(serial);
            }
            Object::Feedback => {
                use zwp_linux_dmabuf_feedback_v1::Event;
                match read(op, body)? {
                    Event::format_table { size, .. } => {
                        let fd = fd.ok_or(Malformed("a message without its descriptor"))?;
                        return Ok(Some(Step::Table { fd, size }));
                    }
                    // Not sent at this version: the groups name their devices.
                    Event::main_device { .. } => {}
                    Event::tranche_target_device { device } => self.arriving.device(&device)?,
                    Event::tranche_flags { flags } => self.arriving.flags(flags),
                    Event::tranche_formats { indices } => self.arriving.indices(&indices)?,
                    Event::tranche_done {} => self.arriving.group_done(),
                    Event::done {} => {
                        let formats = self.arriving.done()?;
                        let before = self.formats.replace(formats);
                        self.formats_changed = before.is_some() && before != self.formats;
                    }
                }
            }
            Object::Params(image) => {
                use zwp_linux_buffer_params_v1::Event;
                match read(op, body)? {
                    Event::created { buffer } => {
                        self.objects.add_theirs(buffer.0, Object::Buffer(image))?;
                        self.image_created(image, buffer.0);
                    }
                    Event::failed {} => self.image_refused(image),
                }
            }
            Object::Toplevel(surface) => {
                let event: xdg_toplevel::Event = read(op, body)?;
                if let Some(of) = self.surface(surface) {
                    of.toplevel_event(&event);
                }
            }
            Object::Decoration(surface) => {
                let zxdg_toplevel_decoration_v1::Event::configure { mode } = read(op, body)?;
                if let Some(of) = self.surface(surface) {
                    of.bar_decided(mode);
                }
            }
            Object::XdgSurface(surface) => {
                let xdg_surface::Event::configure { serial } = read(op, body)?;
                if let Some(of) = self.surface(surface) {
                    of.configured(serial);
                }
            }
            Object::Scale(surface) => {
                let wp_fractional_scale_v1::Event::preferred_scale { scale } = read(op, body)?;
                if scale == 0 {
                    return Err(Malformed("a scale of zero").into());
                }
                if let Some(of) = self.surface(surface) {
                    of.scaled(scale);
                }
            }
            Object::DrawNow(surface) => {
                let wl_callback::Event::done { .. } = read(op, body)?;
                self.objects.end(header.object);
                if let Some(of) = self.surface(surface) {
                    of.draw_now();
                }
            }
            Object::Shown(surface, frame) => {
                use wp_presentation_feedback::Event as Feedback;
                let news = match read(op, body)? {
                    Feedback::sync_output { .. } => return Ok(Some(Step::Idle)),
                    Feedback::discarded {} => Event::Skipped { surface, frame },
                    Feedback::presented {
                        tv_sec_hi,
                        tv_sec_lo,
                        tv_nsec,
                        refresh,
                        flags,
                        ..
                    } => Event::Presented {
                        surface,
                        frame,
                        at: None,
                        at_raw: ((u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo))
                            .saturating_mul(1_000_000_000)
                            .saturating_add(tv_nsec.into()),
                        refresh: (refresh > 0).then(|| Duration::from_nanos(refresh.into())),
                        zero_copy: flags & wp_presentation_feedback::kind::ZERO_COPY != 0,
                    },
                };
                self.objects.end(header.object);
                if self.surface(surface).is_some() {
                    self.tell(news);
                }
            }
            Object::Seat => {
                let event = read(op, body)?;
                self.seat(&event);
            }
            Object::Keyboard => {
                let event = read(op, body)?;
                return self.keyboard(event, fd).map(Some);
            }
            Object::Pointer => {
                let event = read(op, body)?;
                self.pointer(&event);
            }
            // `wl_surface.enter` and `leave` name monitors this side does not bind;
            // `wl_buffer.release` is undefined with explicit sync; the old way to list
            // formats; the rest have no events.
            Object::Surface(_)
            | Object::Buffer(_)
            | Object::Dmabuf
            | Object::Compositor
            | Object::Decorations
            | Object::Syncobj
            | Object::Viewporter
            | Object::CursorShapes
            | Object::CursorShape
            | Object::Scales
            | Object::Viewport(_)
            | Object::SyncSurface(_)
            | Object::Acquires(_)
            | Object::Releases(_) => {}
        }
        Ok(Some(Step::Idle))
    }

    fn display(&mut self, event: wl_display::Event) -> Result<(), PollError> {
        match event {
            wl_display::Event::error {
                object_id,
                code,
                message,
            } => Err(PollError::Protocol {
                interface: self
                    .objects
                    .get(object_id)
                    .map_or("an object that is gone", |entry| {
                        entry.kind().interface().name
                    }),
                code,
                message: Arc::from(message),
            }),
            wl_display::Event::delete_id { id } => {
                // A callback may go without its event, with the window it was asked of.
                if let Some(entry) = self.objects.freed(id)
                    && !entry.ended
                    && let Object::DrawNow(surface) = entry.object
                    && let Some(of) = self.surface(surface)
                {
                    of.draw_lost();
                }
                Ok(())
            }
        }
    }

    fn listing(&mut self, event: wl_registry::Event) -> Result<(), PollError> {
        match event {
            wl_registry::Event::global {
                name,
                interface,
                version,
            } => self.listed.push(Global {
                interface,
                version,
                name,
            }),
            wl_registry::Event::global_remove { name } => {
                let Some(at) = self.listed.iter().position(|global| global.name == name) else {
                    return Ok(());
                };
                let global = self.listed.remove(at);
                self.input.gone(name);
                // The connection goes on, and what was bound does nothing: without explicit
                // sync, no picture would ever come back.
                if self.globals_bound().is_some()
                    && let Some((kind, _)) = NEEDED
                        .iter()
                        .find(|(kind, _)| kind.interface().name == &*global.interface)
                {
                    return Err(PollError::Withdrawn {
                        what: kind.interface().name,
                    });
                }
            }
        }
        Ok(())
    }

    /// What was asked before a round trip has been answered.
    fn round_trip_done(&mut self) -> Result<(), PollError> {
        match self.stage {
            Stage::Listing => {
                self.stage = self.bind().map_or_else(Stage::Refused, Stage::Binding);
            }
            Stage::Binding(globals) => {
                if self.formats.is_none() || self.clock.is_none() {
                    return Err(Malformed("no formats, or no clock, for what was bound").into());
                }
                self.stage = Stage::Ready(globals);
            }
            Stage::Ready(_) | Stage::Refused(_) => {}
        }
        Ok(())
    }

    /// Binds what is needed, or says what is missing.
    fn bind(&mut self) -> Result<Globals, NotOffered> {
        let mut bound = [ObjectId::DISPLAY; NEEDED.len()];
        for ((kind, object), id) in NEEDED.into_iter().zip(&mut bound) {
            (*id, _) = self.bind_one(kind, object)?;
        }
        let [(seat, seat_), (shapes, shapes_)] = HANDS;
        if self.input.wanted != Seat::None {
            self.input.seat = Some(self.bind_one(seat, seat_)?);
        }
        if self.input.wanted.pointer() {
            self.input.shapes = Some(self.bind_one(shapes, shapes_)?.0);
        }
        let [
            compositor,
            wm_base,
            dmabuf,
            syncobj,
            presentation,
            decorations,
            viewporter,
            scales,
        ] = bound;
        let feedback = NewId(self.objects.add(Object::Feedback));
        self.out.write(
            dmabuf,
            &zwp_linux_dmabuf_v1::Request::get_default_feedback { id: feedback },
        );
        let callback = NewId(self.objects.add(Object::Sync));
        self.out
            .write(ObjectId::DISPLAY, &wl_display::Request::sync { callback });
        Ok(Globals {
            compositor,
            wm_base,
            dmabuf,
            syncobj,
            presentation,
            decorations,
            viewporter,
            scales,
        })
    }

    /// Binds one global at its declared version: its object, and the number it goes by.
    fn bind_one(&mut self, kind: Kind, object: Object) -> Result<(ObjectId, u32), NotOffered> {
        let needed: &Interface = kind.interface();
        let offered = self
            .listed
            .iter()
            .find(|global| &*global.interface == needed.name);
        let Some(global) = offered.filter(|global| global.version >= needed.version) else {
            return Err(NotOffered {
                what: needed.name,
                needs: needed.version,
                offered: offered.map(|global| global.version),
            });
        };
        let (name, id) = (global.name, self.objects.add(object));
        let bind = wl_registry::Request::bind {
            name,
            id: Bound {
                interface: needed.name.into(),
                version: needed.version,
                id,
            },
        };
        self.out.write(self.registry, &bind);
        Ok((id, name))
    }

    fn surface(&mut self, id: SurfaceId) -> Option<&mut Surface> {
        self.surfaces.iter_mut().find(|s| s.id() == id)
    }

    fn image(&mut self, id: ImageId) -> Option<&mut Image> {
        self.images.iter_mut().find(|i| i.id() == id)
    }
}

/// Reads an event of the interface the object's declaration named.
fn read<E: Wire>(opcode: u16, body: &[u8]) -> Result<E, Malformed> {
    E::read(opcode, body)
}
