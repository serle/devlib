//! Which object each number stands for, on both sides.

use crate::types::{FrameId, ImageId, SurfaceId};
use crate::wire::{Kind, Malformed, ObjectId};

/// What a number stands for, and whose it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Object {
    Display,
    Registry,
    /// The round trip that ends a stage of connecting.
    Sync,
    Compositor,
    WmBase,
    Decorations,
    Dmabuf,
    Feedback,
    Syncobj,
    Presentation,
    Viewporter,
    Seat,
    Keyboard,
    Pointer,
    /// Makes [`CursorShape`](Self::CursorShape)s.
    CursorShapes,
    CursorShape,
    Scales,
    Surface(SurfaceId),
    XdgSurface(SurfaceId),
    Toplevel(SurfaceId),
    Decoration(SurfaceId),
    SyncSurface(SurfaceId),
    Viewport(SurfaceId),
    Scale(SurfaceId),
    /// The timeline a surface's acquire points are on.
    Acquires(SurfaceId),
    /// What `ask_draw` waits for.
    DrawNow(SurfaceId),
    /// What tells when a frame was shown.
    Shown(SurfaceId, FrameId),
    Params(ImageId),
    Buffer(ImageId),
    /// The timeline an image's release points are on.
    Releases(ImageId),
}

impl Object {
    const fn kind(self) -> Kind {
        match self {
            Self::Display => Kind::wl_display,
            Self::Registry => Kind::wl_registry,
            Self::Sync | Self::DrawNow(_) => Kind::wl_callback,
            Self::Compositor => Kind::wl_compositor,
            Self::WmBase => Kind::xdg_wm_base,
            Self::Decorations => Kind::zxdg_decoration_manager_v1,
            Self::Dmabuf => Kind::zwp_linux_dmabuf_v1,
            Self::Feedback => Kind::zwp_linux_dmabuf_feedback_v1,
            Self::Syncobj => Kind::wp_linux_drm_syncobj_manager_v1,
            Self::Presentation => Kind::wp_presentation,
            Self::Seat => Kind::wl_seat,
            Self::Keyboard => Kind::wl_keyboard,
            Self::Pointer => Kind::wl_pointer,
            Self::CursorShapes => Kind::wp_cursor_shape_manager_v1,
            Self::CursorShape => Kind::wp_cursor_shape_device_v1,
            Self::Viewporter => Kind::wp_viewporter,
            Self::Scales => Kind::wp_fractional_scale_manager_v1,
            Self::Viewport(_) => Kind::wp_viewport,
            Self::Scale(_) => Kind::wp_fractional_scale_v1,
            Self::Surface(_) => Kind::wl_surface,
            Self::XdgSurface(_) => Kind::xdg_surface,
            Self::Toplevel(_) => Kind::xdg_toplevel,
            Self::Decoration(_) => Kind::zxdg_toplevel_decoration_v1,
            Self::SyncSurface(_) => Kind::wp_linux_drm_syncobj_surface_v1,
            Self::Acquires(_) | Self::Releases(_) => Kind::wp_linux_drm_syncobj_timeline_v1,
            Self::Shown(..) => Kind::wp_presentation_feedback,
            Self::Params(_) => Kind::zwp_linux_buffer_params_v1,
            Self::Buffer(_) => Kind::wl_buffer,
        }
    }
}

/// A number in use.
#[derive(Clone, Copy, Debug)]
pub(super) struct Entry {
    pub(super) object: Object,
    /// Destroyed by this side, or by the event that ends it. What it was is kept, because an
    /// event already on its way may carry a descriptor.
    pub(super) ended: bool,
}

impl Entry {
    pub(super) const fn kind(&self) -> Kind {
        self.object.kind()
    }
}

/// How many numbers of its own a connection has.
pub(super) const OURS: usize = 1024;
/// How many of the compositor's it keeps.
const THEIRS: usize = 256;

/// The two tables, of a fixed size: nothing is allocated per frame.
#[derive(Debug)]
pub(super) struct Objects {
    /// By number; 0 names nothing, and 1 is the connection.
    ours: Box<[Option<Entry>]>,
    /// By number from [`ObjectId::SERVER`].
    theirs: Box<[Option<Entry>]>,
    /// Every number of `ours` below this is in use.
    lowest: usize,
    free: usize,
}

impl Objects {
    pub(super) fn new() -> Self {
        let mut ours = vec![None; OURS].into_boxed_slice();
        ours[1] = Some(Entry {
            object: Object::Display,
            ended: false,
        });
        Self {
            ours,
            theirs: vec![None; THEIRS].into_boxed_slice(),
            lowest: 2,
            free: OURS - 2,
        }
    }

    /// How many numbers are free.
    pub(super) const fn free(&self) -> usize {
        self.free
    }

    /// Gives `object` the lowest free number. The caller has asked [`free`](Self::free).
    pub(super) fn add(&mut self, object: Object) -> ObjectId {
        let at = (self.lowest..OURS)
            .find(|at| self.ours[*at].is_none())
            .expect("the caller found room");
        self.ours[at] = Some(Entry {
            object,
            ended: false,
        });
        self.lowest = at + 1;
        self.free -= 1;
        u32::try_from(at)
            .ok()
            .and_then(ObjectId::new)
            .expect("between 2 and 1,023")
    }

    fn slot(&mut self, id: ObjectId) -> Option<&mut Option<Entry>> {
        let id = id.get();
        let (table, at) = match id.checked_sub(ObjectId::SERVER) {
            Some(at) => (&mut self.theirs, at),
            None => (&mut self.ours, id),
        };
        table.get_mut(usize::try_from(at).ok()?)
    }

    pub(super) fn get(&mut self, id: ObjectId) -> Option<Entry> {
        *self.slot(id)?
    }

    /// Marks `id` as destroyed; its number is not free yet.
    pub(super) fn end(&mut self, id: ObjectId) {
        if let Some(Some(entry)) = self.slot(id) {
            entry.ended = true;
        }
    }

    /// The compositor is done with a number of ours: it is free, and what it stood for comes
    /// back.
    pub(super) fn freed(&mut self, id: u32) -> Option<Entry> {
        let at = usize::try_from(id).ok().filter(|at| *at > 1)?;
        let entry = self.ours.get_mut(at)?.take()?;
        self.lowest = self.lowest.min(at);
        self.free += 1;
        Some(entry)
    }

    /// The compositor gives `object` a number of its own. Nothing tells when such a number is
    /// free again but its next use, so one whose object was destroyed is taken over.
    pub(super) fn add_theirs(&mut self, id: ObjectId, object: Object) -> Result<(), Malformed> {
        if id.get() < ObjectId::SERVER {
            return Err(Malformed("a new object with a number of ours"));
        }
        let slot = self
            .slot(id)
            .ok_or(Malformed("a new object's number too high"))?;
        if slot.is_some_and(|entry| !entry.ended) {
            return Err(Malformed("a new object with a number in use"));
        }
        *slot = Some(Entry {
            object,
            ended: false,
        });
        Ok(())
    }
}
