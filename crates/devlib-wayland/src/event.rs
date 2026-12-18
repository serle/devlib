//! What a connection tells its program.

use core::time::Duration;

use worldports::Timestamp;

use crate::input::{Key, Keys, Pointer};
use crate::types::{Bar, FrameId, ImageId, Size, States, SurfaceId};

/// One thing that happened.
///
/// [`Released`](Self::Released), [`Presented`](Self::Presented) and [`Skipped`](Self::Skipped)
/// are news: the last 64 unread ones are kept, and what a release changes is read from the
/// image itself. Input (from [`Focus`](Self::Focus) on) comes after all else, and 256 unread ones
/// are kept. Every other event waits until it is read, the newest of its kind in place of
/// an older one.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Event {
    /// The window has a new size, scale or state: draw at `pixels` from now on.
    Resized {
        /// The window.
        surface: SurfaceId,
        /// Its size in its own units.
        size: Size,
        /// The size of the image that fills it, one pixel for each of the monitor's.
        pixels: Size,
        /// What it is now.
        states: States,
        /// Who draws its title bar.
        bar: Bar,
    },
    /// The user asked for the window to close; the program decides.
    CloseAsked {
        /// The window.
        surface: SurfaceId,
    },
    /// The compositor took the image: it may be shown.
    Imported {
        /// The image.
        image: ImageId,
    },
    /// The compositor cannot use the image: it is never shown.
    ImportRefused {
        /// The image.
        image: ImageId,
    },
    /// The compositor is done with a picture: its image is the program's again.
    Released {
        /// The window that showed it.
        surface: SurfaceId,
        /// The image.
        image: ImageId,
        /// The showing that ended.
        frame: FrameId,
    },
    /// A frame became light.
    Presented {
        /// The window.
        surface: SurfaceId,
        /// The frame.
        frame: FrameId,
        /// When, on the world's clock; `None` where the compositor's clock is not one the world
        /// converts.
        at: Option<Timestamp>,
        /// When, in nanoseconds of the compositor's own clock.
        at_raw: u64,
        /// The time to the monitor's next refresh; `None` where the compositor does not know it.
        refresh: Option<Duration>,
        /// Whether the monitor read the program's own memory, with no copy between.
        zero_copy: bool,
    },
    /// A frame was never shown: a later one took its place, or the window was out of sight.
    Skipped {
        /// The window.
        surface: SurfaceId,
        /// The frame.
        frame: FrameId,
    },
    /// What `ask_draw` asked to be told: a new picture would be seen now.
    DrawNow {
        /// The window.
        surface: SurfaceId,
    },
    /// The window is gone: it was closed, and its last picture is back.
    Closed {
        /// The window.
        surface: SurfaceId,
    },
    /// What could not be sent, because the compositor was not reading, can be sent now.
    Room,
    /// The compositor would now rather have images of other formats and modifiers.
    FormatsChanged,
    /// The window has the keyboard.
    Focus {
        /// The window.
        surface: SurfaceId,
        /// The keys that were down already: not to be read as presses.
        keys: Keys,
    },
    /// The window has the keyboard no more: no key of it is down.
    Unfocus {
        /// The window.
        surface: SurfaceId,
    },
    /// A key went down or up, or repeats.
    Key(Key),
    /// The pointer moved, came, went, pressed or scrolled.
    Pointer(Pointer),
    /// The program read its input too slowly, and some of it is lost: every key and button is to
    /// be taken for up.
    InputLost {
        /// The window that has the keyboard now.
        keyboard: Option<SurfaceId>,
        /// The window the pointer is over now.
        pointer: Option<SurfaceId>,
    },
}
