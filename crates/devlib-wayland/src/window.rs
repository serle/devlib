//! Windows, and the frames they show.

use core::marker::PhantomData;
use core::ops::Deref;
use std::rc::Rc;

use worldports::{FdOf, Os, SyncFile, Timestamp, World};

use crate::compositor::{Compositor, Core};
use crate::error::{CreateError, PollError, Refusal, RequestError, WorldError};
use crate::image::Image;
use crate::input::{Edge, Point, Press};
use crate::io::Acquires;
use crate::link::Standing;
use crate::types::{
    Bar, FrameId, FrameSpec, ImageId, Limits, Mode, Rect, Size, States, SurfaceId, WindowSpec,
};

/// How a picture is shown: what its drawing waits for, and what changed since the last one.
#[must_use = "a frame is shown by `Surface::show`"]
pub struct Frame<'a, W: World> {
    fence: Option<&'a SyncFile<FdOf<W>>>,
    spec: FrameSpec<'a>,
    world: PhantomData<fn() -> W>,
}

impl<'a, W: World> Frame<'a, W> {
    /// The picture is drawn: the GPU and the CPU are done with it.
    pub const fn ready() -> Self {
        Self {
            fence: None,
            spec: FrameSpec {
                part: None,
                changed: None,
                ask_draw: false,
            },
            world: PhantomData,
        }
    }

    /// The picture is drawn once `fence` is raised; the compositor waits for it. The file is
    /// only read.
    pub const fn ready_at(fence: &'a SyncFile<FdOf<W>>) -> Self {
        Self {
            fence: Some(fence),
            ..Self::ready()
        }
    }

    /// Only this part of the image is shown, and fills the window. A program whose images are as
    /// large as its monitor draws each picture into a corner, and needs no new image when its
    /// window changes size.
    pub const fn part(self, part: Rect) -> Self {
        Self {
            spec: FrameSpec {
                part: Some(part),
                ..self.spec
            },
            ..self
        }
    }

    /// Only these parts differ from the window's last picture: the compositor repaints no more.
    /// With more than 64, all of it is said to differ.
    pub const fn changed(self, parts: &'a [Rect]) -> Self {
        Self {
            spec: FrameSpec {
                changed: Some(parts),
                ..self.spec
            },
            ..self
        }
    }

    /// Asks for an [`Event::DrawNow`](crate::Event::DrawNow) when a picture after this one would
    /// be seen.
    pub const fn ask_draw(self) -> Self {
        Self {
            spec: FrameSpec {
                ask_draw: true,
                ..self.spec
            },
            ..self
        }
    }
}

impl<W: World> core::fmt::Debug for Frame<'_, W> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Frame")
            .field("waits", &self.fence.is_some())
            .field("spec", &self.spec)
            .finish()
    }
}

/// What shows pictures: a window is one ([`Window`] derefs to it).
pub struct Surface<W: World> {
    core: Rc<Core<W>>,
    id: SurfaceId,
}

impl<W: World> Surface<W> {
    /// The number events name it by.
    #[must_use]
    pub fn id(&self) -> SurfaceId {
        self.id
    }

    /// Shows `image`. Nothing waits: the frame is written and sent, and the compositor shows it
    /// once its fence is raised. It fills the window: an image of another size than
    /// [`Window::pixels`] is stretched.
    ///
    /// From here until [`Image::is_free`] answers `true`, the image is the compositor's.
    ///
    /// # Errors
    ///
    /// `StillHeld`, `NotImported`, `NoSize`, `BadPart`, `Full`, `Closed`, `Broken`,
    /// `OtherConnection` and `Forked`: nothing was sent, and the image is as it was. `World`
    /// where a call was refused; one of the send itself leaves the frame on its way, which
    /// [`Image::is_free`] then shows by answering `false`.
    pub fn show(&self, image: &Image<W>, frame: Frame<'_, W>) -> Result<FrameId, RequestError> {
        let link = &self.core.link;
        if !core::ptr::eq(&raw const **link, &raw const *image.link) {
            return Err(RequestError::OtherConnection);
        }
        let mut shown = None;
        self.core.request(|io| {
            let prepared = io.session.frame(self.id, image.id(), frame.spec)?;
            let window = io.windows.iter().find(|window| window.surface == self.id);
            let timeline = &window.ok_or(RequestError::Closed)?.timeline;
            let (os, point) = (link.w.os(), prepared.acquire());
            match frame.fence {
                Some(fence) => os
                    .syncobj_import_sync_file(timeline, fence, point)
                    .map_err(WorldError::of("os.syncobj_import_sync_file"))?,
                None => os
                    .syncobj_signal(timeline, point)
                    .map_err(WorldError::of("os.syncobj_signal"))?,
            }
            shown = Some(prepared.commit());
            image.shared.stand(Standing::Held);
            Ok(())
        })?;
        shown.ok_or(RequestError::Closed)
    }

    /// Asks for an [`Event::DrawNow`](crate::Event::DrawNow) when a new picture would be seen,
    /// with no picture. One answer comes however often it is asked.
    ///
    /// # Errors
    ///
    /// `NoSize`, `Full`, `Closed`, `Broken`, `Forked`, `World`.
    pub fn ask_draw(&self) -> Result<(), RequestError> {
        self.core.request(|io| io.session.ask_draw(self.id))
    }

    /// An image whose showing here has ended since this last told of it, and which showing. It
    /// makes no call and needs no event read: for a layer that keeps turns.
    #[must_use]
    pub fn take_released(&self) -> Option<(ImageId, FrameId)> {
        let io = &mut *self.core.io.borrow_mut();
        io.session.take_released(self.id)
    }
}

impl<W: World> core::fmt::Debug for Surface<W> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("Surface").field(&self.id).finish()
    }
}

/// A window on the user's desktop.
///
/// Dropping it closes it: the window disappears, its pictures come back as ever, and
/// [`Event::Closed`](crate::Event::Closed) tells of the last.
///
/// A closed window cannot be shown again:
///
/// ```compile_fail,E0382
/// use devlib_wayland::{Frame, Image, Window};
///
/// fn again<W: worldports::World>(window: Window<W>, image: &Image<W>) {
///     window.close();
///     let _ = window.show(image, Frame::ready());
/// }
/// ```
pub struct Window<W: World> {
    surface: Surface<W>,
}

impl<W: World> Window<W> {
    /// Opens a window. Its first size arrives as [`Event::Resized`](crate::Event::Resized), and
    /// it appears with its first picture.
    ///
    /// # Errors
    ///
    /// The spec back: `BadSize`, `Full`, `Broken`, `Forked`, `World`.
    pub fn open(comp: &Compositor<W>, spec: WindowSpec) -> Result<Self, CreateError<WindowSpec>> {
        Self::send(comp, &spec).map_err(|refusal| CreateError::new(spec, refusal))
    }

    /// [`open`](Self::open), waiting for the first size, which no event tells then: `None` at
    /// `deadline`, and the window is closed again.
    ///
    /// # Errors
    ///
    /// As [`open`](Self::open) but for `Full`; `Ended`.
    pub fn open_by(
        comp: &Compositor<W>,
        spec: WindowSpec,
        deadline: Timestamp,
    ) -> Result<Option<Self>, CreateError<WindowSpec>> {
        let opened = comp
            .when_there_is_room(deadline, || Self::send(comp, &spec))
            .and_then(|window| {
                let Some(window) = window else {
                    return Ok(None);
                };
                let sized = window
                    .core
                    .until(deadline, |io| io.session.take_size(window.id).then_some(()))
                    .map_err(Refusal::Ended)?;
                Ok(sized.map(|()| window))
            });
        opened.map_err(|refusal| CreateError::new(spec, refusal))
    }

    fn send(comp: &Compositor<W>, spec: &WindowSpec) -> Result<Self, Refusal> {
        let core = &comp.core;
        if core.is_forked() {
            return Err(Refusal::Forked);
        }
        let (timeline, export) = core.timeline()?;
        let (id, sent) = {
            let io = &mut *core.io.borrow_mut();
            if io.deaf {
                return Err(Refusal::Broken);
            }
            let id = io.session.open(spec, export)?;
            io.windows.push(Acquires::new(id, timeline));
            (id, io.flush(&core.link))
        };
        // Dropped, and so closed, where the send was refused.
        let window = Self {
            surface: Surface {
                core: Rc::clone(core),
                id,
            },
        };
        sent?;
        Ok(window)
    }

    /// Its size in its own units, as the program has last seen it.
    #[must_use]
    pub fn size(&self) -> Size {
        self.core.io.borrow().session.size(self.id)
    }

    /// The size of the image that fills it with one pixel for each of the monitor's: its size at
    /// the monitor's scale, both as the program has last seen them.
    #[must_use]
    pub fn pixels(&self) -> Size {
        self.core.io.borrow().session.pixels(self.id)
    }

    /// How many of the monitor's pixels each of its units is: 1.5 on a monitor set to 150 %.
    #[must_use]
    pub fn scale(&self) -> f64 {
        self.core.io.borrow().session.scale(self.id)
    }

    /// The same for the largest size the compositor would have it be, where the compositor says:
    /// the monitor without its panels, as a rule. A program that makes its images as large shows a
    /// [`part`](Frame::part) of each, and makes none when the window changes size; only a
    /// fullscreen window is larger.
    #[must_use]
    pub fn most_pixels(&self) -> Option<Size> {
        self.core.io.borrow().session.most_pixels(self.id)
    }

    /// A place in the window, such as a [`Pointer`](crate::Pointer)'s, in the pixels of an image
    /// of [`pixels`](Self::pixels)'s size.
    #[must_use]
    pub fn to_pixels(&self, at: Point) -> Point {
        self.core.io.borrow().session.to_pixels(self.id, at)
    }

    /// What it is now, as the program has last seen it.
    #[must_use]
    pub fn states(&self) -> States {
        self.core.io.borrow().session.states(self.id)
    }

    /// Who draws its title bar.
    #[must_use]
    pub fn bar(&self) -> Bar {
        self.core.io.borrow().session.bar(self.id)
    }

    /// Gives it another title, of which the protocol carries the first 1,024 bytes, up to a NUL.
    ///
    /// # Errors
    ///
    /// `Full`, `Closed`, `Broken`, `Forked`, `World`.
    pub fn set_title(&self, title: &str) -> Result<(), RequestError> {
        self.core.request(|io| io.session.set_title(self.id, title))
    }

    /// Gives it another size, in its own units. [`size`](Self::size) and
    /// [`pixels`](Self::pixels) answer the new one from here on, and the next
    /// [`show`](Surface::show) makes the window that large; no event tells of it. A size the
    /// compositor gives later takes its place: when the user drags an edge, say.
    ///
    /// Where the compositor lays windows out in tiles it keeps the tile as it is, and no event says
    /// so: a smaller window leaves part of it bare, a larger one is cut off. [`States::tiled`] does
    /// not tell such a layout apart, because a compositor may call any window tiled.
    ///
    /// A compositor may not give a window its own size back when it is no longer maximised or
    /// fullscreen: a program that wants that size answers the
    /// [`Event::Resized`](crate::Event::Resized) that says so with this call.
    ///
    /// # Errors
    ///
    /// `SizeHeld` while it is maximised, fullscreen or being dragged by an edge, when the
    /// compositor alone says its size; `BadSize` for a size outside its limits; `NoSize`,
    /// `Closed`, `Broken`, `Forked`.
    pub fn set_size(&self, size: Size) -> Result<(), RequestError> {
        self.core.request(|io| io.session.set_size(self.id, size))
    }

    /// Gives it other limits: its user can drag it no further from the next
    /// [`show`](Surface::show) on. The size it has stays.
    ///
    /// # Errors
    ///
    /// `BadSize` for limits no window has; `Full`, `Closed`, `Broken`, `Forked`, `World`.
    pub fn set_limits(&self, limits: Limits) -> Result<(), RequestError> {
        self.core
            .request(|io| io.session.set_limits(self.id, limits))
    }

    /// Asks for it to become `mode`; what it became arrives as
    /// [`Event::Resized`](crate::Event::Resized).
    ///
    /// # Errors
    ///
    /// `Full`, `Closed`, `Broken`, `Forked`, `World`.
    pub fn set_mode(&self, mode: Mode) -> Result<(), RequestError> {
        self.core.request(|io| io.session.set_mode(self.id, mode))
    }

    /// Lets the user drag the window, from `press` on. The compositor has the pointer from here:
    /// the window is told that it left.
    ///
    /// Only a button going down starts a drag:
    ///
    /// ```compile_fail,E0308
    /// fn on_key<W: worldports::World>(window: &devlib_wayland::Window<W>, key: devlib_wayland::Key) {
    ///     let _ = window.start_move(key);
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// `Full`, `Closed`, `Broken`, `OtherConnection`, `Forked`, `World`.
    pub fn start_move(&self, press: Press) -> Result<(), RequestError> {
        self.core
            .request(|io| io.session.start_move(self.id, press))
    }

    /// Lets the user drag an edge of the window, as [`start_move`](Self::start_move) the whole.
    ///
    /// # Errors
    ///
    /// As [`start_move`](Self::start_move).
    pub fn start_resize(&self, press: Press, edge: Edge) -> Result<(), RequestError> {
        self.core
            .request(|io| io.session.start_resize(self.id, press, edge))
    }

    /// Closes it and keeps it, for a layer that must collect its last pictures: its
    /// [`take_released`](Surface::take_released) goes on until [`is_closed`](Self::is_closed).
    /// Nothing is shown in it again. It never waits and is never refused: where the socket is
    /// full, a later poll sends it.
    pub fn begin_close(&self) {
        if self.core.is_forked() {
            return;
        }
        let io = &mut *self.core.io.borrow_mut();
        io.session.close(self.id);
        // A refused send is met again, and told, by the next poll.
        let _ = io.flush(&self.core.link);
    }

    /// Whether it is closed and its last picture is back.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.core.io.borrow().session.is_closed(self.id)
    }

    /// Closes it, as dropping it does.
    pub fn close(self) {}

    /// Closes it and waits for its last picture: `None` at `deadline`, and the closing goes on
    /// by itself.
    ///
    /// # Errors
    ///
    /// As [`Compositor::poll`].
    pub fn close_by(self, deadline: Timestamp) -> Result<Option<()>, PollError> {
        self.begin_close();
        self.core
            .until(deadline, |io| io.session.is_closed(self.id).then_some(()))
    }
}

impl<W: World> Deref for Window<W> {
    type Target = Surface<W>;
    fn deref(&self) -> &Surface<W> {
        &self.surface
    }
}

impl<W: World> Drop for Window<W> {
    fn drop(&mut self) {
        self.begin_close();
    }
}

impl<W: World> core::fmt::Debug for Window<W> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("Window").field(&self.id).finish()
    }
}
