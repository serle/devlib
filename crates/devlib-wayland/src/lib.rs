//! Windows on a Wayland desktop that show images held in a GPU's memory, for devlib.
//!
//! Wayland is the protocol between a program and the **compositor**, the process that owns the
//! monitor and draws every window on it: messages over a Unix socket, with descriptors beside
//! them. This crate speaks it directly. It opens no library, and draws nothing: a program draws
//! with Vulkan or CUDA into memory that Vulkan exports as a dma-buf, and hands the compositor
//! the descriptor. No pixel is copied on the way.
//!
//! ```no_run
//! use std::time::Duration;
//!
//! use devlib_wayland::{
//!     Compositor, CompositorSpec, Event, Frame, ImageSpec, Size, Window, WindowSpec,
//! };
//! use worldports::{Clock, DmaBuf, FdOf, World};
//!
//! /// Shows one picture of `size` until the user closes the window.
//! fn show<W: World>(
//!     w: &W,
//!     picture: &DmaBuf<FdOf<W>>,
//!     spec: ImageSpec,
//! ) -> Result<(), Box<dyn std::error::Error>> {
//!     let soon = || w.clock().now() + Duration::from_secs(5);
//!     let late = "the compositor did not answer";
//!     let comp = Compositor::connect_by(w, CompositorSpec::default(), soon())?.ok_or(late)?;
//!     let quotes = WindowSpec::new("grid", "SPX options", spec.size);
//!     let window = Window::open_by(&comp, quotes, soon())?.ok_or(late)?;
//!     // SAFETY: the dma-buf holds an image of that size, format and layout, and nothing writes
//!     // it any more.
//!     let image = unsafe { comp.import_by(picture, spec, soon()) }?.ok_or(late)?;
//!     window.show(&image, Frame::ready())?;
//!     loop {
//!         match comp.poll_by(soon())? {
//!             Some(Event::Presented { at, .. }) => println!("on the glass at {at:?}"),
//!             Some(Event::CloseAsked { .. }) => return Ok(()),
//!             _ => {}
//!         }
//!     }
//! }
//! ```
//!
//! # Who may write an image, and when
//!
//! The crate uses **explicit sync**: with every picture go two points on timelines (DRM syncobjs,
//! counters in the kernel). The compositor reads the picture once the **acquire** point is
//! raised, which the fence of the drawing does ([`Frame::ready_at`]); and raises the **release**
//! point when it is done. [`Image::is_free`] is `true` once both are.
//!
//! ```text
//!  program   draw ──► show ─────────────────────────────► is_free: draw again
//!                      │ acquire: "drawn"         ▲ release: "done with it"
//!  compositor          └─► waits ─► shows ─► the next picture takes its place
//! ```
//!
//! Pictures are released out of order at times, so each image has a timeline of its own. No
//! message tells of a release: [`Compositor::poll`] looks at the counters.
//!
//! # Sizes, and scaled monitors
//!
//! A window's size is in units of its own. On a monitor set to 150 %, a window of 1600x900 covers
//! 2400x1350 of the monitor's pixels: [`Window::pixels`] says how many, and an image of that size
//! is shown one to one. Any other is stretched to fill the window.
//!
//! The program gives its window a size with [`Window::set_size`] and bounds with
//! [`Window::set_limits`]; the user and the compositor may give it another, which
//! [`Event::Resized`] tells.
//!
//! [`Frame::part`] shows a part of an image instead. A program that makes its images as large as
//! [`Window::most_pixels`] draws into a corner of them, and makes none when the window changes
//! size.
//!
//! # The keyboard and the pointer
//!
//! A program that wants them names a [`Seat`] in its [`CompositorSpec`]; they then come as events,
//! after every other: a flood of movements delays no release. A [`Key`] is a place on the
//! keyboard ([`KeyCode`]); what it types is in the layout ([`Compositor::keymap`]), a text for a
//! layout library to read. A key that is held repeats as the user has set it, at most once for
//! each poll. Everything the pointer did at one moment is one [`Pointer`], and
//! [`Window::to_pixels`] finds its place in the image.
//!
//! The compositor draws the cursor, by its meaning ([`Compositor::set_cursor`]). A button going
//! down carries a [`Press`], with which the program lets the user drag the window
//! ([`Window::start_move`]) or an edge of it ([`Window::start_resize`]).
//!
//! A program that does not read keeps 256 input events; past those it is told that input was lost
//! ([`Event::InputLost`]), never left to guess.
//!
//! # One version
//!
//! Each protocol is spoken at one version, that of a current compositor
//! ([`wire::Interface::version`]), with no range and no fallback. A compositor that lacks one, or
//! offers less, is refused at connect by name ([`NotOffered`]).
//!
//! # What waits, and what allocates
//!
//! Only calls that end in `_by` wait, to their deadline. A frame is two calls into the kernel
//! (the point, the send), a poll is one receive and one look for each picture the compositor
//! has, and neither allocates. A compositor that does not read is never waited for: what does
//! not fit is refused whole ([`RequestError::Full`]) and [`Event::Room`] says when to try again.
//!
//! When to send a frame is the program's to decide. A compositor draws once per refresh, so one
//! sent just after it has drawn waits a whole refresh; [`Event::Presented`] says when a frame
//! became light and how long a refresh is.
//!
//! # With another I/O loop, or none
//!
//! [`Session`] is the protocol with no I/O: it takes the bytes and descriptors a caller received,
//! and says what to send. The module [`wire`] is the messages alone, both ways.

#[cfg(not(target_os = "linux"))]
compile_error!("devlib supports a Linux host only (kernel 7.0 and later)");

mod compositor;
mod error;
mod event;
mod formats;
mod image;
mod input;
mod io;
mod link;
mod session;
mod types;
mod window;
pub mod wire;

pub use compositor::{Compositor, CompositorSpec, Facts, status};
pub use error::{
    CreateError, DestroyError, NotEnded, NotHeld, NotOffered, PollError, Refusal, RequestError,
    WorldError,
};
pub use event::Event;
pub use formats::Formats;
pub use image::Image;
pub use input::{
    Button, ButtonChange, Cursor, Edge, Key, KeyCode, Keys, Modifiers, Point, Pointer, Press,
    Scroll, Seat,
};
pub use session::{FDS_PER_CALL, Global, Held, Offer, PreparedFrame, Session, Step};
pub use types::{
    Bar, Fourcc, FrameId, FrameSpec, ImageId, ImageSpec, Limits, Mode, Modifier, Plane, Rect, Size,
    States, SurfaceId, WindowSpec,
};
pub use window::{Frame, Surface, Window};
