//! What a failed creation and a failed end hand back: the spec, and the owner.

use core::ffi::c_uint;
use core::fmt;
use std::io;

/// A creation that failed; its spec comes back.
///
/// A struct and not an enum of reasons: every failure hands the spec back beside its reason,
/// for a caller that asks again for less. Which creation it was is the spec's type: the
/// environment's arguments, or a [`MempoolSpec`](crate::MempoolSpec).
#[derive(Debug, thiserror::Error)]
#[error("{entry} failed")]
pub struct CreateError<S> {
    pub(crate) entry: &'static str,
    pub(crate) spec: S,
    pub(crate) source: io::Error,
}

impl<S> CreateError<S> {
    /// What was asked for.
    #[must_use]
    pub fn into_spec(self) -> S {
        self.spec
    }

    /// Why it failed: the code is `rte_errno`'s. Where DPDK's `rte_errno` could not be found
    /// to say why, the error holds the [`LoadError`](devlib::LoadError) that says so.
    #[must_use]
    pub fn error(&self) -> &io::Error {
        &self.source
    }

    /// Both.
    #[must_use]
    pub fn into_parts(self) -> (S, io::Error) {
        (self.spec, self.source)
    }
}

/// Drops the spec.
impl<S> From<CreateError<S>> for io::Error {
    fn from(e: CreateError<S>) -> Self {
        e.source
    }
}

/// Why an owner was not ended.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NotEnded {
    /// Packets of the pool are in a queue or in the program's hands.
    #[error("{packets} packets of the pool are still out")]
    StillOut {
        /// How many.
        packets: c_uint,
    },
    /// Another holder has a count of it: a pool in the environment, or a clone.
    #[error("another holder has a count of it")]
    Shared,
    /// This process is a forked child of the one that made it; nothing was asked of DPDK.
    #[error("a forked child does not end its parent's objects")]
    Forked,
    /// DPDK refused, with `rte_errno`'s reason.
    #[error(transparent)]
    Refused(io::Error),
}

/// An end that did not happen; the owner comes back, still live.
///
/// The same shape as every family's `DestroyError`: the owner beside the reason, taken back
/// with [`into_owner`](Self::into_owner).
#[derive(thiserror::Error)]
#[error("it was not ended")]
pub struct DestroyError<O> {
    pub(crate) owner: O,
    pub(crate) source: NotEnded,
}

impl<O> DestroyError<O> {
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

/// A close that did not happen as asked.
///
/// An enum and not [`DestroyError`] alone: a port's close can fail after DPDK has released the
/// port, when nothing can come back.
#[derive(thiserror::Error)]
#[non_exhaustive]
pub enum CloseError<O> {
    /// It was not closed: the owner comes back, still started.
    #[error(transparent)]
    Kept(DestroyError<O>),
    /// The driver's close failed, and the port was released all the same.
    #[error("the driver's close failed; the port is released")]
    Released(#[source] io::Error),
}

impl<O> CloseError<O> {
    /// The owner, where it came back ([`Kept`](Self::Kept)); `None` once the port is released.
    #[must_use]
    pub fn into_owner(self) -> Option<O> {
        match self {
            Self::Kept(e) => Some(e.into_owner()),
            Self::Released(_) => None,
        }
    }
}

impl<O> fmt::Debug for CloseError<O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Kept(e) => f.debug_tuple("Kept").field(e).finish(),
            Self::Released(e) => f.debug_tuple("Released").field(e).finish(),
        }
    }
}
