//! What a refused call and a refused end hand back.

use core::fmt;

use devlib::EndRefusal;

use crate::abi::CUresult;

/// A driver call that did not answer `SUCCESS`: which, and what it answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{entry} answered {code}")]
pub struct CallError {
    pub(crate) entry: &'static str,
    pub(crate) code: CUresult,
}

impl CallError {
    /// The entry that answered (`cuda.cuMemCreate`).
    #[must_use]
    pub fn entry(&self) -> &'static str {
        self.entry
    }

    /// What it answered.
    #[must_use]
    pub fn code(&self) -> CUresult {
        self.code
    }
}

/// `Ok`, or the entry's refusal.
pub(crate) fn check(entry: &'static str, code: CUresult) -> Result<(), CallError> {
    code.ok().map_err(|code| CallError { entry, code })
}

/// Why an owner was not ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NotEnded {
    /// Another holder has a count of it: it ends when the last count goes.
    #[error("another holder has a count of it")]
    Shared,
    /// This process is a forked child of the one that made it; nothing was asked of the
    /// driver.
    #[error("a forked child does not end its parent's objects")]
    Forked,
    /// The driver refused the end.
    #[error(transparent)]
    Refused(CallError),
}

/// An end that did not happen; the owner comes back, unchanged and still live.
///
/// A struct and not an enum of reasons: every refusal hands the owner back beside its reason,
/// the same shape as every family's `DestroyError`.
#[derive(thiserror::Error)]
#[error("it was not ended")]
pub struct DestroyError<O> {
    owner: O,
    source: NotEnded,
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

    /// The refusal of a counted end, with the owner rebuilt around what came back.
    pub(crate) fn of<T>(
        refusal: EndRefusal<CallError>,
        owner: T,
        wrap: impl FnOnce(T) -> O,
    ) -> Self {
        Self {
            owner: wrap(owner),
            source: match refusal {
                EndRefusal::Shared => NotEnded::Shared,
                EndRefusal::Forked => NotEnded::Forked,
                EndRefusal::Failed(error) => NotEnded::Refused(error),
            },
        }
    }
}

impl<O> fmt::Debug for DestroyError<O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DestroyError")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// A creation refused (an import of another library's memory), with the spec back, its
/// descriptor open and the caller's.
#[derive(Debug, thiserror::Error)]
#[error("{entry}: {source}")]
pub struct CreateError<S> {
    pub(crate) entry: &'static str,
    pub(crate) spec: S,
    pub(crate) source: CreateRefusal,
}

/// Why a creation was refused.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CreateRefusal {
    /// The driver refused (or the context did, in a forked child).
    #[error(transparent)]
    Refused(#[from] CallError),
    /// The world would not duplicate or give up the descriptor; no call was made.
    #[error("the descriptor could not be handed over")]
    Unhanded(#[source] devlib::handover::Refused),
}

impl<S> CreateError<S> {
    /// The entry that refused, or that devlib refused before calling.
    #[must_use]
    pub const fn entry(&self) -> &'static str {
        self.entry
    }

    /// Why.
    #[must_use]
    pub const fn error(&self) -> &CreateRefusal {
        &self.source
    }

    /// The spec, its descriptor open and the caller's.
    #[must_use]
    pub fn into_spec(self) -> S {
        self.spec
    }

    /// Both.
    #[must_use]
    pub fn into_parts(self) -> (S, CreateRefusal) {
        (self.spec, self.source)
    }
}
