//! Why something did not happen.

use core::fmt;
use std::io;
use std::sync::Arc;

use crate::types::{Fourcc, Modifier};
use crate::wire::Malformed;

/// A global the compositor does not offer, or offers at a lower version. A family of protocols
/// is spoken at one version, that of a current compositor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the compositor does not offer {what} {needs}{}", Offered(*.offered))]
pub struct NotOffered {
    /// The interface.
    pub what: &'static str,
    /// The version spoken.
    pub needs: u32,
    /// The version it offers, if any.
    pub offered: Option<u32>,
}

/// A world's call that the machine refused.
#[derive(Clone, Debug, thiserror::Error)]
#[error("{call}: {error}")]
pub struct WorldError {
    call: &'static str,
    error: Arc<io::Error>,
}

impl WorldError {
    /// Says which call answered `error`.
    pub(crate) fn of(call: &'static str) -> impl Fn(io::Error) -> Self {
        move |error| Self {
            call,
            error: Arc::new(error),
        }
    }

    /// The call (`net.send`).
    #[must_use]
    pub fn call(&self) -> &'static str {
        self.call
    }

    /// Its refusal.
    #[must_use]
    pub fn error(&self) -> &io::Error {
        &self.error
    }
}

struct Offered(Option<u32>);

impl fmt::Display for Offered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(version) => write!(f, ", only {version}"),
            None => Ok(()),
        }
    }
}

/// Why a connection has ended. Asked again, it answers the same.
#[derive(Clone, Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PollError {
    /// The compositor has gone. A new one knows nothing of this connection: connect again, and
    /// make windows and images anew.
    #[error("the compositor closed the connection")]
    Closed,
    /// The compositor took back a global this connection uses; what was made of it does nothing
    /// any more.
    #[error("the compositor no longer offers {what}")]
    Withdrawn {
        /// The interface.
        what: &'static str,
    },
    /// The compositor refused a request: a mistake on this side.
    #[error("the compositor refused a request of {interface}, code {code}: {message}")]
    Protocol {
        /// The interface of the object it was about.
        interface: &'static str,
        /// The error's number in that interface.
        code: u32,
        /// What the compositor said.
        message: Arc<str>,
    },
    /// What came is not the protocol.
    #[error("the compositor sent {0}")]
    Malformed(&'static str),
    /// The machine refused a call. The connection goes on: the next poll tries again.
    #[error(transparent)]
    World(#[from] WorldError),
    /// This process is a forked child of the one that connected: nothing was read.
    #[error("a forked child reads nothing from its parent's connection")]
    Forked,
}

impl From<Malformed> for PollError {
    fn from(Malformed(what): Malformed) -> Self {
        Self::Malformed(what)
    }
}

/// Why a frame or a request about a window was not sent. Nothing of it was.
#[derive(Clone, Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RequestError {
    /// The compositor still has the image.
    #[error("the compositor still has the image")]
    StillHeld,
    /// The compositor has not taken the image, or has refused it.
    #[error("the compositor has not taken the image")]
    NotImported,
    /// The compositor has not given the window its first size.
    #[error("the window has no size yet")]
    NoSize,
    /// The part to show is empty, or not within the image.
    #[error("the part to show is not a part of the image")]
    BadPart,
    /// The window is maximised or fullscreen, or its user is dragging an edge: the compositor says
    /// its size.
    #[error("the compositor says the window's size now")]
    SizeHeld,
    /// No window has such a size, or such limits, or this window's limits leave it out.
    #[error("not a size the window may have")]
    BadSize,
    /// The compositor is not reading, and the buffer is full: `Event::Room` says when to try
    /// again.
    #[error("the compositor is not reading")]
    Full,
    /// The window is being closed.
    #[error("the window is being closed")]
    Closed,
    /// The connection has ended; polling says why.
    #[error("the connection has ended")]
    Broken,
    /// The image, or the press, is another connection's.
    #[error("the image, or the press, is another connection's")]
    OtherConnection,
    /// This process is a forked child of the one that connected.
    #[error("a forked child sends nothing on its parent's connection")]
    Forked,
    /// The machine refused a call.
    #[error(transparent)]
    World(#[from] WorldError),
}

/// Why a connection, a window or an image was not made. Nothing of it is left.
#[derive(Clone, Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Refusal {
    /// The environment names no compositor: neither `WAYLAND_DISPLAY` as a path nor
    /// `XDG_RUNTIME_DIR` is set.
    #[error("the environment names no compositor")]
    NoAddress,
    /// The compositor does not offer a protocol this crate speaks.
    #[error(transparent)]
    NotOffered(#[from] NotOffered),
    /// The compositor does not take that format with that modifier.
    #[error("the compositor does not take {format} with modifier {modifier:?}")]
    FormatNotOffered {
        /// The format.
        format: Fourcc,
        /// The modifier.
        modifier: Modifier,
    },
    /// The GPU the compositor draws with has no render node here, and the spec names none.
    #[error("the compositor's GPU, device {device:#x}, has no render node")]
    NoRenderNode {
        /// The device number of a node of that GPU.
        device: u64,
    },
    /// A side of zero or past `i32::MAX`, or a least size above the most.
    #[error("no window or image has such a size")]
    BadSize,
    /// No plane, a gap among the planes, or not one descriptor for each.
    #[error("an image has one to four planes, the first ones filled")]
    BadPlanes,
    /// The compositor could not use the image.
    #[error("the compositor could not use the image")]
    ImageRefused,
    /// The compositor is not reading, and the buffer is full: `Event::Room` says when to try
    /// again.
    #[error("the compositor is not reading")]
    Full,
    /// The connection has ended, or is not ready yet.
    #[error("the connection has ended")]
    Broken,
    /// The connection ended meanwhile.
    #[error(transparent)]
    Ended(PollError),
    /// This process is a forked child of the one that connected.
    #[error("a forked child makes nothing on its parent's connection")]
    Forked,
    /// The machine refused a call.
    #[error(transparent)]
    World(#[from] WorldError),
}

/// Something that was not made: why, with its spec handed back.
#[derive(thiserror::Error)]
#[error("it was not made")]
pub struct CreateError<S> {
    spec: S,
    source: Refusal,
}

impl<S> CreateError<S> {
    pub(crate) fn new(spec: S, source: impl Into<Refusal>) -> Self {
        Self {
            spec,
            source: source.into(),
        }
    }

    /// Why.
    #[must_use]
    pub fn error(&self) -> &Refusal {
        &self.source
    }

    /// The spec.
    #[must_use]
    pub fn into_spec(self) -> S {
        self.spec
    }

    /// Both.
    #[must_use]
    pub fn into_parts(self) -> (S, Refusal) {
        (self.spec, self.source)
    }
}

impl<S> fmt::Debug for CreateError<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreateError")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// Why an owner was not ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NotEnded {
    /// A clone, a window or an image still counts the connection.
    #[error("another holder has a count of it")]
    Shared,
    /// The compositor still has the image.
    #[error("the compositor still has the image")]
    StillHeld,
    /// This process is a forked child of the one that made it; nothing was sent.
    #[error("a forked child does not end its parent's objects")]
    Forked,
}

/// An end that did not happen; the owner comes back, unchanged.
#[derive(thiserror::Error)]
#[error("it was not ended")]
pub struct DestroyError<O> {
    owner: O,
    source: NotEnded,
}

impl<O> DestroyError<O> {
    pub(crate) fn new(owner: O, source: NotEnded) -> Self {
        Self { owner, source }
    }

    /// The owner, still live.
    #[must_use]
    pub fn into_owner(self) -> O {
        self.owner
    }

    /// Why it was not ended.
    #[must_use]
    pub fn error(&self) -> &NotEnded {
        &self.source
    }

    /// Both.
    #[must_use]
    pub fn into_parts(self) -> (O, NotEnded) {
        (self.owner, self.source)
    }
}

impl<O> fmt::Debug for DestroyError<O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DestroyError")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// The compositor does not have the image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the compositor does not have the image")]
pub struct NotHeld;
