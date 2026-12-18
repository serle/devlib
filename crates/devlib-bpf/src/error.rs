//! What a failed call answers, and what a failed creation hands back with it.

use core::fmt;
use core::mem::ManuallyDrop;
use std::io;

use crate::abi;

/// A creation that failed; the spec comes back.
///
/// A struct and not an enum of reasons: every failure hands the spec back beside its reason.
/// Which creation it was is the spec's type, and the message names the entry that failed
/// (`bpf.bpf_object__load failed`), which for an object is also the step it got to.
///
/// [`error`](Self::error) is the host's error for the code libbpf answered. One of libbpf's
/// own codes, from 4000 up ([`codes`](crate::codes)), is carried the same way: read it with
/// `raw_os_error`.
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

    /// The entry that failed, as the world was told it (`bpf.bpf_object__load`).
    pub fn entry(&self) -> &'static str {
        self.entry
    }

    /// Both the spec and the reason.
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

/// A call that failed, and nothing to hand back: a lookup by name, a query, a detach.
#[derive(Debug, thiserror::Error)]
#[error("{entry} failed")]
pub struct CallError {
    pub(crate) entry: &'static str,
    pub(crate) source: io::Error,
}

impl CallError {
    /// Why it failed.
    #[must_use]
    pub fn error(&self) -> &io::Error {
        &self.source
    }

    /// The entry that failed, as the world was told it (`bpf.bpf_xdp_query`).
    #[must_use]
    pub fn entry(&self) -> &'static str {
        self.entry
    }

    /// A failed call that answered a negated code.
    pub(crate) fn negated(entry: &'static str, answer: i32) -> Self {
        Self {
            entry,
            source: io::Error::from_raw_os_error(answer.saturating_neg()),
        }
    }

    /// A failed call that answered null, with the code in `errno`.
    pub(crate) fn errno(entry: &'static str) -> Self {
        Self {
            entry,
            source: io::Error::last_os_error(),
        }
    }
}

impl From<CallError> for io::Error {
    fn from(e: CallError) -> Self {
        e.source
    }
}

/// What a map answers that is not the entry asked for.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MapError {
    /// libbpf, or the kernel behind it, refused the call.
    #[error(transparent)]
    Call(#[from] CallError),
    /// The map is not one an `AF_XDP` socket can be put in: nothing was written.
    #[error(
        "the map is no socket map: its kind is {}, with {key_size}-byte keys and {value_size}-byte values",
        kind.0
    )]
    NotSocketMap {
        /// The map's kind.
        kind: abi::bpf_map_type,
        /// The size of its keys, in bytes.
        key_size: u32,
        /// The size of its values, in bytes.
        value_size: u32,
    },
    /// The map's memory cannot be shared with the process as one range: it is neither an array
    /// declared `BPF_F_MMAPABLE` nor an arena, or it is an arena declared `BPF_F_SEGV_ON_FAULT`,
    /// in which the process's access to a page no program has allocated is a `SIGSEGV`. Nothing
    /// was mapped.
    #[error("the map's memory is not shared with the process: its kind is {}, flags {flags:#x}", kind.0)]
    NotMappable {
        /// The map's kind.
        kind: abi::bpf_map_type,
        /// The flags it was declared with.
        flags: u32,
    },
}

impl MapError {
    /// The host's error where a call failed; `None` for a map of the wrong kind.
    #[must_use]
    pub fn error(&self) -> Option<&io::Error> {
        match self {
            Self::Call(e) => Some(e.error()),
            Self::NotSocketMap { .. } | Self::NotMappable { .. } => None,
        }
    }
}

/// `EINVAL`: a spec refused before the library is called.
pub(crate) fn invalid() -> io::Error {
    io::Error::from_raw_os_error(devlib::errno::EINVAL.get())
}

/// Ends an owner whose object is no longer its own (the library freed it): drops the one
/// field that holds something of this program's (its entry, with the world in it), and runs
/// no drop of the owner itself, which would free again.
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

    use super::{CallError, MapError, spent};
    use crate::abi;

    /// An owner as the ones here are: a handle of the library's, and one field that holds
    /// something of the program's. Its own drop is the free that must not run again.
    struct Owner {
        raw: usize,
        lib: Arc<u8>,
    }

    impl Drop for Owner {
        fn drop(&mut self) {
            panic!(
                "the owner's drop ran: the object {} would be freed twice",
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

    #[test]
    fn a_negated_answer_is_its_code_and_one_of_the_librarys_own_is_carried_whole() {
        let e = CallError::negated("bpf.bpf_object__load", -13);
        assert_eq!(e.error().raw_os_error(), Some(13));
        assert_eq!(e.to_string(), "bpf.bpf_object__load failed");
        let own = CallError::negated("bpf.bpf_object__open_mem", -4001);
        assert_eq!(own.error().raw_os_error(), Some(crate::codes::FORMAT.get()));
        assert_eq!(CallError::negated("x", i32::MIN).entry(), "x");
        let wrong = MapError::NotSocketMap {
            kind: abi::bpf_map_type::ARRAY,
            key_size: 4,
            value_size: 8,
        };
        assert!(wrong.error().is_none());
        assert_eq!(
            wrong.to_string(),
            "the map is no socket map: its kind is 2, with 4-byte keys and 8-byte values"
        );
        assert_eq!(
            MapError::from(e)
                .error()
                .and_then(std::io::Error::raw_os_error),
            Some(13)
        );
    }
}
