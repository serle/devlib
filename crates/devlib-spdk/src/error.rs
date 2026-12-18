//! What a failed creation and a failed detach hand back: the spec, and the owner.

use core::fmt;
use core::mem::ManuallyDrop;
use std::io;

use devlib::EndRefusal;
use devlib::errno::{EBUSY, EDEADLK, EINVAL, EPERM};

/// A creation that failed; the spec comes back.
///
/// A struct and not an enum of reasons: every failure hands the spec back beside its reason.
/// Which creation it was is the spec's type, and the message names the entry that was, or
/// would have been, called (`spdk.spdk_nvme_connect failed`).
///
/// SPDK gives no reason for a failed allocation, connect or queue pair: the answer is a null
/// pointer and nothing else, and `errno` is not the reason. [`error`](Self::error) then says
/// only that, as an error of kind [`io::ErrorKind::Other`]; SPDK's log has the words.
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

/// A detach that failed; the owner comes back, still attached and whole.
///
/// SPDK 26.01's detach has one failure, no memory for its own bookkeeping, and it comes
/// before anything of the controller is touched, on every transport: the reference is not
/// given up and no shutdown has begun. The other failure is this crate's own, a forked child,
/// where the library is never called. So what comes back may be used as before, detached
/// again, or dropped.
#[derive(thiserror::Error)]
#[error("{entry} failed")]
pub struct DestroyError<O> {
    pub(crate) entry: &'static str,
    pub(crate) owner: O,
    pub(crate) source: io::Error,
}

impl<O> DestroyError<O> {
    /// The owner, still attached.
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

/// Drops the owner, whose drop detaches once more, and waits for the controller's shutdown as
/// `detach` does: `controller.detach()?` in a function that answers `io::Result` can
/// therefore wait where the code shows no call.
impl<O> From<DestroyError<O>> for io::Error {
    fn from(e: DestroyError<O>) -> Self {
        e.source
    }
}

/// The failure SPDK gives no reason for: a null pointer, and nothing more.
pub(crate) fn unexplained() -> io::Error {
    io::Error::other("the library gave no reason; its log has the words")
}

/// `EDEADLK`: refused before the library is called, inside a handler of a pair of the
/// controller, a callback under its admin queue, or its reset (the owner's rule: cross-pair
/// work goes back to the poll loop).
pub(crate) fn in_handler() -> io::Error {
    io::Error::from_raw_os_error(EDEADLK.get())
}

/// `EINVAL`: a spec refused before the library is called.
pub(crate) fn invalid() -> io::Error {
    io::Error::from_raw_os_error(EINVAL.get())
}

/// `EPERM`: a detach asked for in a forked child, where no call is made.
pub(crate) fn forked() -> io::Error {
    io::Error::from_raw_os_error(EPERM.get())
}

/// The refusal of a counted owner's end, with the owner back: `EBUSY` while another count is
/// held, `EPERM` in a process that did not make it, or the call's own failure.
pub(crate) fn ended<O>(
    entry: &'static str,
    owner: O,
    why: EndRefusal<io::Error>,
) -> DestroyError<O> {
    let source = match why {
        EndRefusal::Shared => io::Error::from_raw_os_error(EBUSY.get()),
        EndRefusal::Forked => forked(),
        EndRefusal::Failed(e) => e,
    };
    DestroyError {
        entry,
        owner,
        source,
    }
}

/// Ends an owner whose object is no longer its own (the library destroyed it, or the program
/// took it raw): drops the one field that holds something of this program's (its entry, with
/// the world in it), and runs no drop of the owner itself, which would destroy.
pub(crate) fn spent<O, L>(owner: ManuallyDrop<O>, held: fn(&O) -> &L) {
    let held: *const L = held(&owner);
    // SAFETY: the field is live, it is read once, and `owner` is never dropped: so what it
    // holds is dropped exactly once, here.
    drop(unsafe { held.read() });
}

#[cfg(test)]
mod tests {
    use core::mem::ManuallyDrop;
    use std::sync::Arc;

    use super::spent;

    /// An owner as the three here are: a handle of the library's, and one field that holds
    /// something of the program's. Its own drop is the destroy that must not run again.
    struct Owner {
        raw: usize,
        lib: Arc<u8>,
    }

    impl Drop for Owner {
        fn drop(&mut self) {
            panic!(
                "the owner's drop ran: the object {} would be destroyed twice",
                self.raw
            );
        }
    }

    #[test]
    fn a_spent_owner_drops_what_it_holds_once_and_never_itself() {
        let held = Arc::new(7);
        let owner = ManuallyDrop::new(Owner {
            raw: 0x5a,
            lib: Arc::clone(&held),
        });
        assert_eq!(Arc::strong_count(&held), 2);
        spent(owner, |owner| &owner.lib);
        assert_eq!(
            Arc::strong_count(&held),
            1,
            "dropped once: Miri would say twice"
        );
    }
}
