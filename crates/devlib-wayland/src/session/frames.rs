//! The frames a window shows.

use super::buffers::Outgoing;
use super::images::{Held, halves};
use super::objects::Object;
use super::{Globals, Session};
use crate::error::RequestError;
use crate::types::{FrameId, FrameSpec, ImageId, Rect, Size, SurfaceId};
use crate::wire::{
    Fixed, NewId, ObjectId, wl_surface, wp_linux_drm_syncobj_surface_v1, wp_presentation,
    wp_viewport, xdg_surface,
};

/// The most rectangles sent with a frame; with more, the whole picture is said to have changed.
const RECTS: usize = 64;

/// Which part of its pictures a window shows, and at what size: the compositor keeps both from
/// one frame to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Viewed {
    part: Option<Rect>,
    size: Option<Size>,
}

impl Viewed {
    /// Sends what `next` has that this has not, and becomes it.
    fn change<O>(&mut self, next: Self, viewport: ObjectId, out: &mut Outgoing<O>) {
        if next.part != self.part {
            let [x, y, width, height] = next.part.and_then(source).unwrap_or([Fixed::MINUS_ONE; 4]);
            let request = wp_viewport::Request::set_source {
                x,
                y,
                width,
                height,
            };
            out.write(viewport, &request);
        }
        if next.size != self.size
            && let Some((width, height)) = next.size.and_then(Size::signed)
        {
            out.write(
                viewport,
                &wp_viewport::Request::set_destination { width, height },
            );
        }
        *self = next;
    }
}

/// A part as the protocol's numbers; `None` past what they hold.
fn source(part: Rect) -> Option<[Fixed; 4]> {
    Some([
        Fixed::whole(part.x)?,
        Fixed::whole(part.y)?,
        Fixed::whole(part.width)?,
        Fixed::whole(part.height)?,
    ])
}

/// A frame with room for all of it: its points are known, and
/// [`commit`](Self::commit) cannot fail. Dropped, it sends nothing.
#[derive(Debug)]
#[must_use = "a frame that is not committed is not shown"]
pub struct PreparedFrame<'a, I, O> {
    session: &'a mut Session<I, O>,
    globals: Globals,
    /// The window's and the image's place in the session's lists.
    surface: usize,
    image: usize,
    buffer: ObjectId,
    spec: FrameSpec<'a>,
}

impl<I, O> PreparedFrame<'_, I, O> {
    /// The point of the window's timeline to give the fence of the drawing, before
    /// [`commit`](Self::commit).
    #[must_use]
    pub fn acquire(&self) -> u64 {
        self.session.surfaces[self.surface].frames + 1
    }

    /// The point of the image's timeline the compositor raises when it is done.
    #[must_use]
    pub fn release(&self) -> u64 {
        self.session.images[self.image].next_point()
    }

    /// Writes the frame whole.
    pub fn commit(self) -> FrameId {
        let (acquire, release) = (self.acquire(), self.release());
        let Self {
            session,
            globals,
            surface,
            image,
            buffer,
            spec,
        } = self;
        let Session {
            objects,
            out,
            surfaces,
            images,
            ..
        } = session;
        let (surface, image) = (&mut surfaces[surface], &mut images[image]);
        let frame = FrameId(acquire);
        surface.frames = acquire;

        if let Some(seen) = surface.seen
            && !core::mem::replace(&mut surface.acknowledged, true)
        {
            let serial = seen.serial;
            out.write(surface.xdg, &xdg_surface::Request::ack_configure { serial });
        }
        surface.viewed.change(
            Viewed {
                part: spec.part,
                size: surface.seen.map(|seen| seen.size),
            },
            surface.viewport,
            out,
        );
        let on = surface.surface;
        out.write(
            on,
            &wl_surface::Request::attach {
                buffer: Some(buffer),
                x: 0,
                y: 0,
            },
        );
        match spec.changed {
            Some(rects) => {
                for rect in rects {
                    out.write(on, &damage(*rect));
                }
            }
            None => out.write(
                on,
                &damage(Rect {
                    x: 0,
                    y: 0,
                    width: image.size().width,
                    height: image.size().height,
                }),
            ),
        }
        let [point_hi, point_lo] = halves(acquire);
        out.write(
            surface.sync,
            &wp_linux_drm_syncobj_surface_v1::Request::set_acquire_point {
                timeline: surface.acquires,
                point_hi,
                point_lo,
            },
        );
        let [point_hi, point_lo] = halves(release);
        out.write(
            surface.sync,
            &wp_linux_drm_syncobj_surface_v1::Request::set_release_point {
                timeline: image.timeline(),
                point_hi,
                point_lo,
            },
        );
        let callback = NewId(objects.add(Object::Shown(surface.id(), frame)));
        out.write(
            globals.presentation,
            &wp_presentation::Request::feedback {
                surface: on,
                callback,
            },
        );
        if spec.ask_draw && !core::mem::replace(&mut surface.draw_asked, true) {
            let callback = NewId(objects.add(Object::DrawNow(surface.id())));
            out.write(on, &wl_surface::Request::frame { callback });
        }
        out.write(on, &wl_surface::Request::commit {});
        image.hold(Held {
            image: image.id(),
            surface: surface.id(),
            frame,
            release,
            acquire,
        });
        frame
    }
}

fn damage(rect: Rect) -> wl_surface::Request {
    let int = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
    wl_surface::Request::damage_buffer {
        x: int(rect.x),
        y: int(rect.y),
        width: int(rect.width),
        height: int(rect.height),
    }
}

impl<I, O> Session<I, O> {
    /// Readies a frame: `image`, or a part of it, in window `surface`. It fills the window: where
    /// it is not of [`pixels`](Self::pixels)'s size, the compositor stretches it.
    ///
    /// # Errors
    ///
    /// `StillHeld` while the compositor has the image, `NotImported` until it has taken it,
    /// `NoSize` before the window's first size, `BadPart` for a part that is empty or not in the
    /// image, `Full` where the frame does not fit now, `Closed` and `Broken` after the end.
    /// Nothing was sent.
    pub fn frame<'a>(
        &'a mut self,
        surface: SurfaceId,
        image: ImageId,
        mut spec: FrameSpec<'a>,
    ) -> Result<PreparedFrame<'a, I, O>, RequestError> {
        let surface = self.open_window(surface)?;
        let globals = self.globals_bound().ok_or(RequestError::Broken)?;
        let image = self
            .images
            .iter()
            .position(|i| i.id() == image)
            .ok_or(RequestError::NotImported)?;
        let picture = &self.images[image];
        let buffer = picture.buffer().ok_or(RequestError::NotImported)?;
        if picture.held().is_some() {
            return Err(RequestError::StillHeld);
        }
        if self.surfaces[surface].seen.is_none() {
            return Err(RequestError::NoSize);
        }
        if let Some(part) = spec.part
            && (!part.is_in(picture.size()) || source(part).is_none())
        {
            return Err(RequestError::BadPart);
        }
        spec.changed = spec.changed.filter(|rects| rects.len() <= RECTS);
        // `attach` 20, `damage_buffer` 24 each, the two points 20 each, `feedback` 16, `commit` 8;
        // `ack_configure` 12, `frame` 12,
        // `set_source` 24 and `set_destination` 16 where they are due.
        let bytes = 84 + 24 * spec.changed.map_or(1, <[Rect]>::len) + 64;
        if !self.has_room(bytes, 0, 2) {
            return Err(RequestError::Full);
        }
        Ok(PreparedFrame {
            session: self,
            globals,
            surface,
            image,
            buffer,
            spec,
        })
    }
}
