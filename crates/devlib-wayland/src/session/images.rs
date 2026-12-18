//! Images: their import, the pictures they are part of, and their end.

use super::Session;
use super::objects::Object;
use crate::error::{NotHeld, Refusal};
use crate::event::Event;
use crate::types::{FrameId, ImageId, ImageSpec, Size, SurfaceId};
use crate::wire::{
    NewId, ObjectId, wl_buffer, wp_linux_drm_syncobj_manager_v1, wp_linux_drm_syncobj_timeline_v1,
    zwp_linux_buffer_params_v1, zwp_linux_dmabuf_v1,
};

/// A picture the compositor has, and what must be raised before its image is the program's
/// again.
///
/// Both points count: the compositor may release a picture it never used before the drawing
/// into it has ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    /// The image.
    pub image: ImageId,
    /// The window showing it.
    pub surface: SurfaceId,
    /// The showing.
    pub frame: FrameId,
    /// The point to look for on the image's own timeline.
    pub release: u64,
    /// The point to look for on the window's timeline.
    pub acquire: u64,
}

/// What the compositor has said of an image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Importing {
        params: ObjectId,
    },
    /// Answered, and the object that asked is still to be destroyed.
    Answered {
        params: ObjectId,
        buffer: Option<ObjectId>,
    },
    Settled {
        buffer: Option<ObjectId>,
    },
}

/// One image.
#[derive(Debug)]
pub(super) struct Image {
    id: ImageId,
    size: Size,
    state: State,
    timeline: ObjectId,
    /// The last point promised on its timeline.
    point: u64,
    held: Option<Held>,
    /// The last showing that ended, until it is taken.
    returned: Option<(SurfaceId, FrameId)>,
    news: Option<Event>,
    dropped: bool,
}

impl Image {
    pub(super) const fn id(&self) -> ImageId {
        self.id
    }

    pub(super) const fn size(&self) -> Size {
        self.size
    }

    pub(super) fn next_event(&mut self) -> Option<Event> {
        self.news.take()
    }

    pub(super) const fn held(&self) -> Option<&Held> {
        self.held.as_ref()
    }

    /// Its buffer, once the compositor took it.
    pub(super) const fn buffer(&self) -> Option<ObjectId> {
        match self.state {
            State::Importing { .. } => None,
            State::Answered { buffer, .. } | State::Settled { buffer } => buffer,
        }
    }

    pub(super) const fn timeline(&self) -> ObjectId {
        self.timeline
    }

    /// The point the next showing is released at.
    pub(super) const fn next_point(&self) -> u64 {
        self.point + 1
    }

    /// Shown: held until both points of `held` are raised.
    pub(super) fn hold(&mut self, held: Held) {
        self.point = held.release;
        self.held = Some(held);
        self.returned = None;
    }

    fn take_returned(&mut self, surface: SurfaceId) -> Option<(ImageId, FrameId)> {
        let (_, frame) = self.returned.take_if(|(of, _)| *of == surface)?;
        Some((self.id, frame))
    }
}

impl<I, O> Session<I, O> {
    /// Sends an image for the compositor to import: `planes` has one descriptor of its dma-buf
    /// for each plane of `spec`, and `timeline` is a syncobj of the image's own, on which the
    /// compositor raises a point for each showing it has ended.
    ///
    /// The answer is an [`Event::Imported`] or [`Event::ImportRefused`].
    ///
    /// # Errors
    ///
    /// `Full` where it does not fit now, `FormatNotOffered` for a format and modifier the
    /// compositor does not take, `BadSize` and `BadPlanes` for what no image has, `Broken` once the
    /// connection has ended or before it is ready. Nothing was sent.
    pub fn import(
        &mut self,
        spec: &ImageSpec,
        planes: impl ExactSizeIterator<Item = O>,
        timeline: O,
    ) -> Result<ImageId, Refusal> {
        let (width, height) = spec.size.signed().ok_or(Refusal::BadSize)?;
        let count = spec.planes.iter().take_while(|p| p.is_some()).count();
        if count == 0 || count != spec.planes.iter().flatten().count() || planes.len() != count {
            return Err(Refusal::BadPlanes);
        }
        let globals = match self.globals_bound() {
            Some(globals) if self.is_ready() && !self.is_over() => globals,
            _ => return Err(Refusal::Broken),
        };
        let formats = self.formats().ok_or(Refusal::Broken)?;
        if !formats.pairs().contains(&(spec.format, spec.modifier)) {
            return Err(Refusal::FormatNotOffered {
                format: spec.format,
                modifier: spec.modifier,
            });
        }
        // `create_params` 12, `add` 28 for each plane, `create` 24, `import_timeline` 12.
        if !self.has_room(48 + 28 * count, count + 1, 2) {
            return Err(Refusal::Full);
        }
        let id = ImageId(self.next_id());
        let params = self.objects.add(Object::Params(id));
        let releases = self.objects.add(Object::Releases(id));
        self.out.write(
            globals.dmabuf,
            &zwp_linux_dmabuf_v1::Request::create_params {
                params_id: NewId(params),
            },
        );
        let [modifier_hi, modifier_lo] = halves(spec.modifier.0);
        for ((index, plane), fd) in (0..).zip(spec.planes.iter().flatten()).zip(planes) {
            self.out
                .write_with(params, fd, |fd| zwp_linux_buffer_params_v1::Request::add {
                    fd,
                    plane_idx: index,
                    offset: plane.offset,
                    stride: plane.pitch,
                    modifier_hi,
                    modifier_lo,
                });
        }
        // `create` and not `create_immed`: a refusal of the second may end the connection.
        self.out.write(
            params,
            &zwp_linux_buffer_params_v1::Request::create {
                width,
                height,
                format: spec.format.0,
                flags: 0,
            },
        );
        self.out.write_with(globals.syncobj, timeline, |fd| {
            wp_linux_drm_syncobj_manager_v1::Request::import_timeline {
                id: NewId(releases),
                fd,
            }
        });
        self.images.push(Image {
            id,
            size: spec.size,
            state: State::Importing { params },
            timeline: releases,
            point: 0,
            held: None,
            returned: None,
            news: None,
            dropped: false,
        });
        Ok(id)
    }

    pub(super) fn image_created(&mut self, id: ImageId, buffer: ObjectId) {
        self.image_answered(id, Some(buffer), Event::Imported { image: id });
    }

    pub(super) fn image_refused(&mut self, id: ImageId) {
        self.image_answered(id, None, Event::ImportRefused { image: id });
    }

    fn image_answered(&mut self, id: ImageId, buffer: Option<ObjectId>, news: Event) {
        if let Some(image) = self.image(id)
            && let State::Importing { params } = image.state
        {
            image.state = State::Answered { params, buffer };
            image.news = (!image.dropped).then_some(news);
        }
    }

    /// Whether the compositor has taken the image: `None` until it has answered, and for an
    /// image that is gone.
    #[must_use]
    pub fn is_imported(&self, id: ImageId) -> Option<bool> {
        let image = self.images.iter().find(|image| image.id == id)?;
        match image.state {
            State::Importing { .. } => None,
            State::Answered { buffer, .. } | State::Settled { buffer } => Some(buffer.is_some()),
        }
    }

    /// Whether the image is still the session's: one that was dropped goes once the compositor
    /// is done with it.
    #[must_use]
    pub fn has_image(&self, id: ImageId) -> bool {
        self.images.iter().any(|image| image.id == id)
    }

    /// Takes the answer to an image's import as read: no event tells of it.
    pub fn take_answer(&mut self, id: ImageId) {
        if let Some(image) = self.image(id) {
            image.news = None;
        }
    }

    /// The picture of this image the compositor has, if any.
    #[must_use]
    pub fn held_of(&self, id: ImageId) -> Option<Held> {
        self.held().find(|held| held.image == id).copied()
    }

    /// Every picture the compositor has.
    pub fn held(&self) -> impl Iterator<Item = &Held> {
        self.images.iter().filter_map(Image::held)
    }

    /// Both points of this image's showing have been raised ([`Held`]): the program may draw in
    /// it again.
    ///
    /// # Errors
    ///
    /// `NotHeld` for an image the compositor does not have.
    pub fn released(&mut self, id: ImageId) -> Result<(), NotHeld> {
        let image = self.image(id).ok_or(NotHeld)?;
        let held = image.held.take().ok_or(NotHeld)?;
        image.returned = Some((held.surface, held.frame));
        if !image.dropped {
            self.tell(Event::Released {
                surface: held.surface,
                image: held.image,
                frame: held.frame,
            });
        }
        self.settle();
        Ok(())
    }

    /// An image whose showing in `surface` has ended since the last time this told of it, and
    /// which showing. What an event would tell is told here too, so a caller that keeps turns
    /// needs no event.
    pub fn take_released(&mut self, surface: SurfaceId) -> Option<(ImageId, FrameId)> {
        self.images
            .iter_mut()
            .find_map(|image| image.take_returned(surface))
    }

    /// Ends the image as soon as the compositor is done with it.
    pub fn drop_image(&mut self, id: ImageId) {
        if let Some(image) = self.image(id) {
            image.dropped = true;
            image.news = None;
            self.settle();
        }
    }

    /// Sends the destruction of what is no longer needed, as far as there is room.
    pub(super) fn settle_images(&mut self) {
        let Self {
            images,
            objects,
            out,
            ..
        } = self;
        images.retain_mut(|image| {
            if let State::Answered { params, buffer } = image.state
                && out.has_room(8, 0)
            {
                out.write(params, &zwp_linux_buffer_params_v1::Request::destroy {});
                objects.end(params);
                image.state = State::Settled { buffer };
            }
            let State::Settled { buffer } = image.state else {
                return true;
            };
            if !image.dropped || image.held.is_some() || !out.has_room(16, 0) {
                return true;
            }
            if let Some(buffer) = buffer {
                out.write(buffer, &wl_buffer::Request::destroy {});
                objects.end(buffer);
            }
            out.write(
                image.timeline,
                &wp_linux_drm_syncobj_timeline_v1::Request::destroy {},
            );
            objects.end(image.timeline);
            false
        });
    }
}

/// A 64-bit number as the protocol sends it: the high half first.
pub(super) const fn halves(of: u64) -> [u32; 2] {
    [(of >> 32) as u32, (of & 0xffff_ffff) as u32]
}
