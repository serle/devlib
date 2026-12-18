//! Windows: their opening, what the compositor makes of them, the frames they show, and their
//! closing.

use super::Session;
use super::frames::Viewed;
use super::images::Held;
use super::objects::Object;
use crate::error::{Refusal, RequestError};
use crate::event::Event;
use crate::input::Point;
use crate::types::{Bar, Limits, Mode, Size, States, SurfaceId, WindowSpec};
use crate::wire::{
    NewId, ObjectId, wl_compositor, wl_surface, wp_fractional_scale_manager_v1,
    wp_fractional_scale_v1, wp_linux_drm_syncobj_manager_v1, wp_linux_drm_syncobj_surface_v1,
    wp_linux_drm_syncobj_timeline_v1, wp_viewport, wp_viewporter, xdg_surface, xdg_toplevel,
    xdg_wm_base, zxdg_decoration_manager_v1, zxdg_toplevel_decoration_v1,
};

/// The longest text sent: other implementations refuse a message above 4,096 bytes.
const TEXT: usize = 1024;
/// How many parts a scale of one has: a scale is told in 120ths.
const ONE: u32 = 120;

/// What the compositor made of a window, all of one `configure`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Configured {
    pub(super) serial: u32,
    /// The size as it was said, 0 for a side the window is to choose.
    said: (i32, i32),
    /// Its size.
    pub(super) size: Size,
    /// The largest size the compositor would have it be, where it says.
    bounds: Option<Size>,
    states: States,
    bar: Bar,
}

/// How far closing has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Closing {
    No,
    /// Asked for, and not sent yet.
    Asked,
    /// The window shows nothing; its last pictures are on their way back.
    Unmapped,
    /// Every object is destroyed, and the program is still to be told.
    Gone,
}

/// One window.
#[derive(Debug)]
pub(super) struct Surface {
    id: SurfaceId,
    pub(super) surface: ObjectId,
    pub(super) xdg: ObjectId,
    toplevel: ObjectId,
    decoration: ObjectId,
    pub(super) sync: ObjectId,
    pub(super) viewport: ObjectId,
    scale_object: ObjectId,
    /// The timeline its acquire points are on; a frame's point is the frame's number.
    pub(super) acquires: ObjectId,
    /// The size the program asked for, last by [`Session::set_size`], and whether that counts.
    wished: Size,
    ours: bool,
    /// The least and most sizes it may have, 0 for none.
    limits: [(i32, i32); 2],
    /// What has come and is not closed by its `configure` yet.
    coming: Configured,
    /// The newest whole one, until the program has seen it.
    newest: Option<Configured>,
    /// The one the program has seen: the next frame is drawn for it.
    pub(super) seen: Option<Configured>,
    /// Whether the compositor has been told of `seen`.
    pub(super) acknowledged: bool,
    /// The newest scale, in 120ths, and the one the program has seen.
    scale: u32,
    scale_seen: u32,
    /// What the compositor was last told to show, and how large.
    pub(super) viewed: Viewed,
    close_asked: bool,
    /// A "draw now" is asked for and has not come.
    pub(super) draw_asked: bool,
    /// One has come, and the program has not read it.
    draw_now: bool,
    pub(super) frames: u64,
    closing: Closing,
}

impl Surface {
    pub(super) const fn id(&self) -> SurfaceId {
        self.id
    }

    pub(super) fn toplevel_event(&mut self, event: &xdg_toplevel::Event) {
        match event {
            xdg_toplevel::Event::configure {
                width,
                height,
                states,
            } => {
                self.coming.said = (*width, *height);
                self.coming.states = states_of(states);
            }
            xdg_toplevel::Event::close {} => self.close_asked = true,
            xdg_toplevel::Event::configure_bounds { width, height } => {
                let side = |n: i32| u32::try_from(n).ok().filter(|n| *n > 0);
                self.coming.bounds = side(*width)
                    .zip(side(*height))
                    .map(|(width, height)| Size::new(width, height));
            }
            xdg_toplevel::Event::wm_capabilities { .. } => {}
        }
    }

    pub(super) fn bar_decided(&mut self, mode: u32) {
        self.coming.bar = if mode == zxdg_toplevel_decoration_v1::mode::SERVER_SIDE {
            Bar::Theirs
        } else {
            Bar::Yours
        };
    }

    pub(super) fn configured(&mut self, serial: u32) {
        self.coming.serial = serial;
        self.newest = Some(self.coming);
    }

    pub(super) fn draw_now(&mut self) {
        self.draw_asked = false;
        self.draw_now = true;
    }

    pub(super) fn draw_lost(&mut self) {
        self.draw_asked = false;
    }

    pub(super) fn scaled(&mut self, scale: u32) {
        self.scale = scale;
    }

    /// The newest size, states and scale become the ones the program has seen; they are
    /// answered where any is new.
    fn see(&mut self) -> Option<Configured> {
        if let Some(mut newest) = self.newest.take() {
            // A compositor says the last size it gave again with every change of state, such as
            // the loss of attention: said twice, it is no answer to what the program asked for.
            let again = self.seen.is_some_and(|seen| seen.said == newest.said);
            if newest.states.rule_size() || !again && newest.said != (0, 0) {
                self.ours = false;
            }
            newest.size = if self.ours {
                self.wished
            } else {
                let side = |said: i32, wished: u32| match u32::try_from(said) {
                    Ok(0) | Err(_) => wished,
                    Ok(said) => said,
                };
                Size::new(
                    side(newest.said.0, self.wished.width),
                    side(newest.said.1, self.wished.height),
                )
            };
            self.seen = Some(newest);
            self.acknowledged = false;
        } else if self.scale == self.scale_seen {
            return None;
        }
        // A scale alone has nothing to acknowledge, and says nothing before the first size.
        let seen = self.seen?;
        self.scale_seen = self.scale;
        Some(seen)
    }

    /// The size the next picture is shown at.
    fn size(&self) -> Size {
        self.seen.map_or(self.wished, |seen| seen.size)
    }

    /// The size of the image that fills the window, each pixel of it one of the monitor's.
    fn pixels(&self) -> Size {
        self.scaled_up(self.size())
    }

    /// `size` in the monitor's pixels.
    fn scaled_up(&self, size: Size) -> Size {
        let side = |length: u32| {
            let scaled = u64::from(length) * u64::from(self.scale_seen) + u64::from(ONE / 2);
            u32::try_from(scaled / u64::from(ONE)).map_or(i32::MAX as u32, |n| n.max(1))
        };
        Size::new(side(size.width), side(size.height))
    }

    pub(super) fn next_event(&mut self) -> Option<Event> {
        let surface = self.id;
        if self.closing != Closing::No {
            return None;
        }
        if let Some(Configured {
            size, states, bar, ..
        }) = self.see()
        {
            return Some(Event::Resized {
                surface,
                size,
                pixels: self.pixels(),
                states,
                bar,
            });
        }
        if core::mem::take(&mut self.close_asked) {
            return Some(Event::CloseAsked { surface });
        }
        core::mem::take(&mut self.draw_now).then_some(Event::DrawNow { surface })
    }
}

/// Reads a `configure`'s states, an array of numbers.
fn states_of(bytes: &[u8]) -> States {
    use xdg_toplevel::state;
    let mut states = States::default();
    for word in bytes.as_chunks::<4>().0 {
        match u32::from_ne_bytes(*word) {
            state::MAXIMIZED => states.maximised = true,
            state::FULLSCREEN => states.fullscreen = true,
            state::RESIZING => states.resizing = true,
            state::ACTIVATED => states.active = true,
            state::TILED_LEFT | state::TILED_RIGHT | state::TILED_TOP | state::TILED_BOTTOM => {
                states.tiled = true;
            }
            state::SUSPENDED => states.suspended = true,
            _ => {}
        }
    }
    states
}

/// `text`, cut to what is sent, at a character's end. The protocol's strings end at their first
/// NUL, and a compositor ends the connection over one with more behind it.
fn cut(text: &str) -> Box<str> {
    let text = text.split('\0').next().unwrap_or_default();
    text[..text.floor_char_boundary(TEXT)].into()
}

/// A window's least and most sizes as the protocol wants them, 0 for none.
fn bounds(limits: Limits, size: Size) -> Option<[(i32, i32); 2]> {
    Some(match limits {
        Limits::Free => [(0, 0); 2],
        Limits::Fixed => [size.signed()?; 2],
        Limits::Between(least, most) if least.fits(most) => [least.signed()?, most.signed()?],
        Limits::Between(..) => return None,
    })
}

impl<I, O> Session<I, O> {
    /// Opens a window; `timeline` is a syncobj of its own, on which the program raises a point
    /// for each frame's drawing. It shows nothing until its first size has come
    /// ([`Event::Resized`], or [`take_size`](Self::take_size)) and a frame was sent.
    ///
    /// # Errors
    ///
    /// `Full` where it does not fit now, `BadSize` for a size or limits no window has, `Broken`
    /// once the connection has ended or before it is ready. Nothing was sent.
    pub fn open(&mut self, spec: &WindowSpec, timeline: O) -> Result<SurfaceId, Refusal> {
        spec.size.signed().ok_or(Refusal::BadSize)?;
        let [least, most] = bounds(spec.limits, spec.size).ok_or(Refusal::BadSize)?;
        let globals = match self.globals_bound() {
            Some(globals) if self.is_ready() && !self.is_over() => globals,
            _ => return Err(Refusal::Broken),
        };
        let (title, app_id) = (cut(&spec.title), cut(&spec.app));
        // 200 bytes but for the two texts, each padded and ended.
        if !self.has_room(208 + title.len() + app_id.len(), 1, 8) {
            return Err(Refusal::Full);
        }
        let id = SurfaceId(self.next_id());
        let Self { objects, out, .. } = self;
        let surface = objects.add(Object::Surface(id));
        let xdg = objects.add(Object::XdgSurface(id));
        let toplevel = objects.add(Object::Toplevel(id));
        let decoration = objects.add(Object::Decoration(id));
        let sync = objects.add(Object::SyncSurface(id));
        let acquires = objects.add(Object::Acquires(id));
        let viewport = objects.add(Object::Viewport(id));
        let scale_object = objects.add(Object::Scale(id));

        out.write(
            globals.compositor,
            &wl_compositor::Request::create_surface { id: NewId(surface) },
        );
        out.write(
            globals.wm_base,
            &xdg_wm_base::Request::get_xdg_surface {
                id: NewId(xdg),
                surface,
            },
        );
        out.write(
            xdg,
            &xdg_surface::Request::get_toplevel {
                id: NewId(toplevel),
            },
        );
        out.write(
            globals.decorations,
            &zxdg_decoration_manager_v1::Request::get_toplevel_decoration {
                id: NewId(decoration),
                toplevel,
            },
        );
        out.write(
            decoration,
            &zxdg_toplevel_decoration_v1::Request::set_mode {
                mode: match spec.bar {
                    Bar::Theirs => zxdg_toplevel_decoration_v1::mode::SERVER_SIDE,
                    Bar::Yours => zxdg_toplevel_decoration_v1::mode::CLIENT_SIDE,
                },
            },
        );
        let set_min = xdg_toplevel::Request::set_min_size {
            width: least.0,
            height: least.1,
        };
        let set_max = xdg_toplevel::Request::set_max_size {
            width: most.0,
            height: most.1,
        };
        for request in [
            xdg_toplevel::Request::set_title { title },
            xdg_toplevel::Request::set_app_id { app_id },
            set_min,
            set_max,
        ] {
            out.write(toplevel, &request);
        }
        out.write(
            globals.syncobj,
            &wp_linux_drm_syncobj_manager_v1::Request::get_surface {
                id: NewId(sync),
                surface,
            },
        );
        out.write_with(globals.syncobj, timeline, |fd| {
            wp_linux_drm_syncobj_manager_v1::Request::import_timeline {
                id: NewId(acquires),
                fd,
            }
        });
        out.write(
            globals.viewporter,
            &wp_viewporter::Request::get_viewport {
                id: NewId(viewport),
                surface,
            },
        );
        // Asked for before the first commit, the scale comes no later than the first size.
        out.write(
            globals.scales,
            &wp_fractional_scale_manager_v1::Request::get_fractional_scale {
                id: NewId(scale_object),
                surface,
            },
        );
        // With no picture: it asks for the first size.
        out.write(surface, &wl_surface::Request::commit {});

        self.surfaces.push(Surface {
            id,
            surface,
            xdg,
            toplevel,
            decoration,
            sync,
            viewport,
            scale_object,
            acquires,
            wished: spec.size,
            ours: false,
            limits: [least, most],
            coming: Configured {
                serial: 0,
                said: (0, 0),
                size: spec.size,
                bounds: None,
                states: States::default(),
                bar: spec.bar,
            },
            newest: None,
            seen: None,
            acknowledged: false,
            scale: ONE,
            scale_seen: ONE,
            viewed: Viewed::default(),
            close_asked: false,
            draw_asked: false,
            draw_now: false,
            frames: 0,
            closing: Closing::No,
        });
        Ok(id)
    }

    fn window(&self, id: SurfaceId) -> Option<&Surface> {
        self.surfaces.iter().find(|surface| surface.id == id)
    }

    /// The window for a request: there, not being closed, on a connection that lives.
    pub(super) fn open_window(&self, id: SurfaceId) -> Result<usize, RequestError> {
        if self.is_over() {
            return Err(RequestError::Broken);
        }
        self.surfaces
            .iter()
            .position(|surface| surface.id == id && surface.closing == Closing::No)
            .ok_or(RequestError::Closed)
    }

    /// Takes the newest size as seen without its event, and says whether the window has one.
    pub fn take_size(&mut self, id: SurfaceId) -> bool {
        self.surface(id).is_some_and(|surface| {
            surface.see();
            surface.seen.is_some()
        })
    }

    /// The size the program has last seen, or the one it asked for.
    #[must_use]
    pub fn size(&self, id: SurfaceId) -> Size {
        self.window(id).map_or_else(Size::default, Surface::size)
    }

    /// The size of the image that fills the window at the scale the program has last seen, each
    /// pixel of it one of the monitor's.
    #[must_use]
    pub fn pixels(&self, id: SurfaceId) -> Size {
        self.window(id).map_or_else(Size::default, Surface::pixels)
    }

    /// How many of the monitor's pixels each unit of the window is, as the program has last seen.
    #[must_use]
    pub fn scale(&self, id: SurfaceId) -> f64 {
        let scale = self.window(id).map_or(ONE, |surface| surface.scale_seen);
        f64::from(scale) / f64::from(ONE)
    }

    /// A place in the window, in the monitor's pixels.
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "a scale in 120ths is far below 2^23"
    )]
    pub fn to_pixels(&self, id: SurfaceId, at: Point) -> Point {
        let scale = self.window(id).map_or(ONE, |surface| surface.scale_seen) as f32 / ONE as f32;
        Point {
            x: at.x * scale,
            y: at.y * scale,
        }
    }

    /// The same for the largest size the compositor would have the window be, where it says.
    #[must_use]
    pub fn most_pixels(&self, id: SurfaceId) -> Option<Size> {
        let surface = self.window(id)?;
        Some(surface.scaled_up(surface.seen?.bounds?))
    }

    /// The states the program has last seen.
    #[must_use]
    pub fn states(&self, id: SurfaceId) -> States {
        let seen = self.window(id).and_then(|surface| surface.seen);
        seen.map_or_else(States::default, |seen| seen.states)
    }

    /// Who draws its title bar, as the program has last seen.
    #[must_use]
    pub fn bar(&self, id: SurfaceId) -> Bar {
        self.window(id).map_or_else(Bar::default, |surface| {
            surface.seen.map_or(surface.coming.bar, |seen| seen.bar)
        })
    }

    /// Asks to be told when a new picture would be seen ([`Event::DrawNow`]), with no picture.
    /// One answer comes however often it is asked.
    ///
    /// # Errors
    ///
    /// `NoSize` before the window's first frame's size, `Full`, `Closed` and `Broken` as
    /// [`frame`](Self::frame). Nothing was sent.
    pub fn ask_draw(&mut self, surface: SurfaceId) -> Result<(), RequestError> {
        let at = self.open_window(surface)?;
        if self.surfaces[at].seen.is_none() {
            return Err(RequestError::NoSize);
        }
        if self.surfaces[at].draw_asked {
            return Ok(());
        }
        if !self.has_room(20, 0, 1) {
            return Err(RequestError::Full);
        }
        let callback = NewId(self.objects.add(Object::DrawNow(surface)));
        let on = self.surfaces[at].surface;
        self.surfaces[at].draw_asked = true;
        self.out.write(on, &wl_surface::Request::frame { callback });
        self.out.write(on, &wl_surface::Request::commit {});
        Ok(())
    }

    /// Gives the window another size, in its own units. It counts from here for
    /// [`size`](Self::size) and [`pixels`](Self::pixels), and the window has it from its next
    /// frame on. No event tells of it. A size the compositor gives later takes its place.
    ///
    /// # Errors
    ///
    /// `SizeHeld` while the window is maximised, fullscreen or being dragged by an edge; `BadSize`
    /// for a size no window has, or outside the window's limits; `NoSize` before its first size;
    /// `Closed` and `Broken`.
    pub fn set_size(&mut self, surface: SurfaceId, size: Size) -> Result<(), RequestError> {
        let at = self.open_window(surface)?;
        let surface = &mut self.surfaces[at];
        let seen = surface.seen.as_mut().ok_or(RequestError::NoSize)?;
        if seen.states.rule_size() {
            return Err(RequestError::SizeHeld);
        }
        let (width, height) = size.signed().ok_or(RequestError::BadSize)?;
        let [least, most] = surface.limits;
        let within =
            |side: i32, least: i32, most: i32| side >= least && (most == 0 || side <= most);
        if !within(width, least.0, most.0) || !within(height, least.1, most.1) {
            return Err(RequestError::BadSize);
        }
        seen.size = size;
        surface.wished = size;
        surface.ours = true;
        Ok(())
    }

    /// Gives the window other limits. They bind its user from its next frame on, and
    /// [`set_size`](Self::set_size) at once; the size it has is not changed.
    ///
    /// # Errors
    ///
    /// `BadSize` for limits no window has; `Full`, `Closed` and `Broken` as
    /// [`frame`](Self::frame). Nothing was sent.
    pub fn set_limits(&mut self, surface: SurfaceId, limits: Limits) -> Result<(), RequestError> {
        use xdg_toplevel::Request;
        let [least, most] = bounds(limits, self.size(surface)).ok_or(RequestError::BadSize)?;
        // With no most size in between: the new least one may be above the old most one.
        let requests =
            [(0, 0), most].map(|(width, height)| Request::set_max_size { width, height });
        let [none, set_max] = requests;
        let set_min = Request::set_min_size {
            width: least.0,
            height: least.1,
        };
        self.toplevel(surface, 48, [none, set_min, set_max])?;
        if let Some(surface) = self.surface(surface) {
            surface.limits = [least, most];
        }
        Ok(())
    }

    /// Gives the window another title, of which the protocol carries the first 1,024 bytes, up to
    /// a NUL.
    ///
    /// # Errors
    ///
    /// `Full`, `Closed` and `Broken` as [`frame`](Self::frame). Nothing was sent.
    pub fn set_title(&mut self, surface: SurfaceId, title: &str) -> Result<(), RequestError> {
        let title = cut(title);
        self.toplevel(
            surface,
            16 + title.len(),
            [xdg_toplevel::Request::set_title { title }],
        )
    }

    /// Asks for the window to become `mode`; what it became arrives as [`Event::Resized`].
    ///
    /// # Errors
    ///
    /// `Full`, `Closed` and `Broken` as [`frame`](Self::frame). Nothing was sent.
    pub fn set_mode(&mut self, surface: SurfaceId, mode: Mode) -> Result<(), RequestError> {
        use xdg_toplevel::Request;
        let requests = match mode {
            Mode::Normal => [Request::unset_fullscreen {}, Request::unset_maximized {}],
            Mode::Maximised => [Request::unset_fullscreen {}, Request::set_maximized {}],
            Mode::Fullscreen => {
                return self.toplevel(surface, 12, [Request::set_fullscreen { output: None }]);
            }
            Mode::Minimised => return self.toplevel(surface, 8, [Request::set_minimized {}]),
        };
        self.toplevel(surface, 16, requests)
    }

    /// Sends `requests`, of `bytes` together at most, about the window.
    pub(super) fn toplevel<const N: usize>(
        &mut self,
        surface: SurfaceId,
        bytes: usize,
        requests: [xdg_toplevel::Request; N],
    ) -> Result<(), RequestError> {
        let at = self.open_window(surface)?;
        if !self.has_room(bytes, 0, 0) {
            return Err(RequestError::Full);
        }
        for request in &requests {
            self.out.write(self.surfaces[at].toplevel, request);
        }
        Ok(())
    }

    /// Closes the window: at once where there is room, otherwise as soon as there is. Its last
    /// pictures come back as ever, and then [`Event::Closed`] comes.
    pub fn close(&mut self, surface: SurfaceId) {
        if let Some(surface) = self.surface(surface)
            && surface.closing == Closing::No
        {
            surface.closing = Closing::Asked;
            let id = surface.id;
            self.input.forget(id);
            self.settle();
        }
    }

    /// Whether the window is closed and its last picture is back.
    #[must_use]
    pub fn is_closed(&self, surface: SurfaceId) -> bool {
        self.window(surface)
            .is_none_or(|surface| surface.closing == Closing::Gone)
    }

    pub(super) fn closed_window(&mut self) -> Option<Event> {
        let gone = |surface: &Surface| surface.closing == Closing::Gone;
        let at = self.surfaces.iter().position(gone)?;
        let surface = self.surfaces.remove(at).id;
        Some(Event::Closed { surface })
    }

    /// Sends what closing windows still need, as far as there is room.
    pub(super) fn settle_windows(&mut self) {
        let Self {
            surfaces,
            images,
            objects,
            out,
            ..
        } = self;
        for surface in surfaces {
            if surface.closing == Closing::Asked && out.has_room(28, 0) {
                let nothing = wl_surface::Request::attach {
                    buffer: None,
                    x: 0,
                    y: 0,
                };
                out.write(surface.surface, &nothing);
                out.write(surface.surface, &wl_surface::Request::commit {});
                surface.closing = Closing::Unmapped;
            }
            // The protocol does not say what becomes of a release point whose surface is gone.
            let shown = |held: &Held| held.surface == surface.id;
            if surface.closing != Closing::Unmapped
                || images.iter().filter_map(|image| image.held()).any(shown)
                || !out.has_room(64, 0)
            {
                continue;
            }
            // The role before what it is a role of, and the title bar before the role.
            out.write(
                surface.decoration,
                &zxdg_toplevel_decoration_v1::Request::destroy {},
            );
            out.write(surface.toplevel, &xdg_toplevel::Request::destroy {});
            out.write(surface.xdg, &xdg_surface::Request::destroy {});
            out.write(
                surface.sync,
                &wp_linux_drm_syncobj_surface_v1::Request::destroy {},
            );
            out.write(
                surface.acquires,
                &wp_linux_drm_syncobj_timeline_v1::Request::destroy {},
            );
            out.write(surface.viewport, &wp_viewport::Request::destroy {});
            out.write(
                surface.scale_object,
                &wp_fractional_scale_v1::Request::destroy {},
            );
            out.write(surface.surface, &wl_surface::Request::destroy {});
            for id in [
                surface.decoration,
                surface.toplevel,
                surface.xdg,
                surface.sync,
                surface.viewport,
                surface.scale_object,
                surface.acquires,
                surface.surface,
            ] {
                objects.end(id);
            }
            surface.closing = Closing::Gone;
        }
    }
}
