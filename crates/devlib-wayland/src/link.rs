//! What an image shares with the connection it was made on: the socket, and the two marks that
//! cross threads.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use devlib::{Undo, Undone};
use worldports::{FdOf, Syncobj, UnixStreamOf, World};

use crate::types::{ImageId, Size};

/// The connection as every owner of it counts it: the socket closes with the last count.
pub(crate) struct Link<W: World> {
    pub(crate) w: W,
    pub(crate) socket: UnixStreamOf<W>,
}

impl<W: World> Undo for Link<W> {
    type World = W;
    const WHAT: &'static str = "a Wayland connection";

    fn world(&self) -> &W {
        &self.w
    }

    /// Nothing is asked of the compositor: it ends everything of a client whose socket closes,
    /// and the socket closes as this is dropped.
    fn undo(&mut self) -> Undone {
        Undone::Done
    }
}

/// What an image is to its program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Standing {
    /// The compositor has not answered yet.
    Importing,
    /// It may be drawn in and shown.
    Free,
    /// The compositor has it.
    Held,
    /// The compositor cannot use it.
    Refused,
}

/// An image as its owner and the polling thread share it. Each mark has one writer: the
/// standing is the polling thread's, the drop is the owner's.
pub(crate) struct Shared<W: World> {
    pub(crate) id: ImageId,
    pub(crate) size: Size,
    /// Where the compositor raises a point for each showing it has ended.
    pub(crate) releases: Syncobj<FdOf<W>>,
    standing: AtomicU8,
    dropped: AtomicBool,
}

impl<W: World> Shared<W> {
    pub(crate) fn new(id: ImageId, size: Size, releases: Syncobj<FdOf<W>>) -> Self {
        Self {
            id,
            size,
            releases,
            standing: AtomicU8::new(Standing::Importing as u8),
            dropped: AtomicBool::new(false),
        }
    }

    /// `Free` read here happens after the polling thread saw the points raised.
    pub(crate) fn standing(&self) -> Standing {
        match self.standing.load(Ordering::Acquire) {
            0 => Standing::Importing,
            1 => Standing::Free,
            2 => Standing::Held,
            _ => Standing::Refused,
        }
    }

    /// The polling thread's only.
    pub(crate) fn stand(&self, standing: Standing) {
        self.standing.store(standing as u8, Ordering::Release);
    }

    /// The owner is gone: the polling thread ends the image.
    pub(crate) fn drop_it(&self) {
        self.dropped.store(true, Ordering::Release);
    }

    pub(crate) fn is_dropped(&self) -> bool {
        self.dropped.load(Ordering::Acquire)
    }
}
