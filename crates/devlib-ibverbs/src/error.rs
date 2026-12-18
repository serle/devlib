//! What a failed creation and a failed destroy hand back: the spec, and the owner.

use core::fmt;
use std::io;

use devlib::EndRefusal;
use devlib::errno::{EBUSY, EINVAL, EPERM};

/// A creation that failed; the spec comes back.
///
/// A struct and not an enum of reasons: every failure hands the spec back beside its reason.
/// Which creation it was is the spec's type, and the message names the entry that was, or
/// would have been, called (`ibverbs.ibv_create_cq failed`).
#[derive(thiserror::Error)]
#[error("{entry} failed")]
pub struct CreateError<S> {
    pub(crate) entry: &'static str,
    pub(crate) spec: S,
    pub(crate) source: io::Error,
}

impl<S> CreateError<S> {
    /// What was asked for.
    pub fn into_spec(self) -> S {
        self.spec
    }

    /// Why it failed.
    pub fn error(&self) -> &io::Error {
        &self.source
    }

    /// Both.
    pub fn into_parts(self) -> (S, io::Error) {
        (self.spec, self.source)
    }
}

impl<S> fmt::Debug for CreateError<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreateError")
            .field("entry", &self.entry)
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// Drops the spec.
impl<S> From<CreateError<S>> for io::Error {
    fn from(e: CreateError<S>) -> Self {
        e.source
    }
}

/// A destroy that failed; the owner comes back, and the kernel still holds what it owns.
///
/// What comes back is for destroying again, or dropping, and for nothing else. Where the
/// failure is this crate's own (a forked child, a test's refusal) the library was never
/// called and the object is whole. Where the library answered it, the kernel refused and the
/// object is still registered there, but a provider may have begun on its own part first:
/// mlx5 asks the kernel before it touches anything; irdma (Intel E810) destroys the object's
/// lock first, and for a completion queue frees the buffers a resize left, and only then
/// asks. A completion channel is the library's own and is whole.
#[derive(thiserror::Error)]
#[error("{entry} failed")]
pub struct DestroyError<O> {
    pub(crate) entry: &'static str,
    pub(crate) owner: O,
    pub(crate) source: io::Error,
}

impl<O> DestroyError<O> {
    /// The owner, whose object the kernel still holds: destroy it again, or drop it.
    pub fn into_owner(self) -> O {
        self.owner
    }

    /// Why it failed.
    pub fn error(&self) -> &io::Error {
        &self.source
    }

    /// Both.
    pub fn into_parts(self) -> (O, io::Error) {
        (self.owner, self.source)
    }
}

impl<O> fmt::Debug for DestroyError<O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DestroyError")
            .field("entry", &self.entry)
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// Drops the owner, whose drop tries once more, and may wait as `destroy` does (a completion
/// queue waits until every event it was given is acknowledged): `owner.destroy()?` in a
/// function that answers `io::Result` can therefore wait where the code shows no call.
impl<O> From<DestroyError<O>> for io::Error {
    fn from(e: DestroyError<O>) -> Self {
        e.source
    }
}

/// `EINVAL`: a spec refused before the library is called.
pub(crate) fn invalid() -> io::Error {
    io::Error::from_raw_os_error(EINVAL.get())
}

/// `EPERM`: a destroy asked for in a forked child, where no call is made.
pub(crate) fn forked() -> io::Error {
    io::Error::from_raw_os_error(EPERM.get())
}

/// `EBUSY`: an end asked for while another count is held, where no call is made.
pub(crate) fn busy() -> io::Error {
    io::Error::from_raw_os_error(EBUSY.get())
}

/// The error of a counted owner's refused end: the owner back, with `EBUSY` for another count,
/// `EPERM` in a process that did not make it, or the library's failure.
pub(crate) fn ended<O>(
    entry: &'static str,
    owner: O,
    why: EndRefusal<io::Error>,
) -> DestroyError<O> {
    let source = match why {
        EndRefusal::Shared => busy(),
        EndRefusal::Forked => forked(),
        EndRefusal::Failed(source) => source,
    };
    DestroyError {
        entry,
        owner,
        source,
    }
}
