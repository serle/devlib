//! Images: memory the compositor shows.

use std::sync::Arc;

use devlib::Counted;
use worldports::World;

use crate::error::{DestroyError, NotEnded};
use crate::link::{Link, Shared, Standing};
use crate::types::{ImageId, Size};

/// An image the compositor was given, in a dma-buf.
///
/// It may be shown in any window of its connection, by one frame at a time: from then until
/// [`is_free`](Self::is_free) answers `true` again, nothing may write it. It may cross to
/// another thread and be dropped there. A dropped image stays the compositor's until its last
/// showing has ended.
///
/// The program keeps the memory itself alive while its own GPU draws in it; the compositor has
/// a descriptor of its own.
pub struct Image<W: World> {
    pub(crate) shared: Arc<Shared<W>>,
    pub(crate) link: Counted<Link<W>>,
}

impl<W: World> Image<W> {
    /// The number events name it by.
    #[must_use]
    pub fn id(&self) -> ImageId {
        self.shared.id
    }

    /// Its size in pixels.
    #[must_use]
    pub fn size(&self) -> Size {
        self.shared.size
    }

    /// Whether the program may draw in it and show it: the compositor has taken it, has
    /// released its last showing, and the drawing that showing waited for has ended. As of the
    /// last poll; it makes no call.
    #[must_use]
    pub fn is_free(&self) -> bool {
        self.shared.standing() == Standing::Free
    }

    /// Ends the image, if the compositor does not have it.
    ///
    /// Dropping it does the same without asking: the compositor then keeps it to the end of its
    /// last showing.
    ///
    /// # Errors
    ///
    /// The image back: `StillHeld` while the compositor has it, `Forked` in a process that did
    /// not connect.
    pub fn destroy(self) -> Result<(), DestroyError<Self>> {
        if !self.link.creator().is_current(&self.link.w) {
            return Err(DestroyError::new(self, NotEnded::Forked));
        }
        if self.shared.standing() == Standing::Held {
            return Err(DestroyError::new(self, NotEnded::StillHeld));
        }
        Ok(())
    }
}

impl<W: World> Drop for Image<W> {
    fn drop(&mut self) {
        // A forked child's copy of the mark is its own, and nobody there polls.
        self.shared.drop_it();
    }
}

impl<W: World> core::fmt::Debug for Image<W> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Image")
            .field("id", &self.shared.id)
            .field("size", &self.shared.size)
            .field("standing", &self.shared.standing())
            .finish_non_exhaustive()
    }
}
