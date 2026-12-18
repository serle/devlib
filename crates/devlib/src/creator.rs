//! The process that made an owner: [`Creator`].
//!
//! An owner of a library's object (a protection domain, a context, a map) is inherited by a
//! forked child as bytes, while the object stays the parent's: the child shares the parent's
//! command descriptor, and an undo made there would end the parent's object. So every owner
//! records its creator, and its drop undoes nothing in another process: the object is leaked
//! there, and stays the parent's.

use worldports::{Os, Pid, ProcessIdentity, World};

/// The process that made an owner: its pid and, where the world can read it, its pidfs inode.
///
/// The pid alone tells a forked child from its parent in one pid namespace. It does not where a
/// child is the first process of a namespace of its own and the parent was too (both are pid
/// 1), and a pid can be reused once its process has ended: the pidfs inode is a process's
/// identity for as long as the host runs, so where both readings have it, it decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Creator {
    pid: Pid,
    identity: Option<ProcessIdentity>,
}

impl Creator {
    /// Records the calling process as the creator.
    ///
    /// Reads the pid, and the process's identity (two calls of the world); a world that cannot
    /// answer the identity records the pid alone.
    #[must_use]
    pub fn of<W: World>(w: &W) -> Self {
        let pid = w.os().getpid();
        Self {
            pid,
            identity: identity(w),
        }
    }

    /// Records the calling process as the creator of an object it makes over `parents`, if it
    /// made each of them: `None` in a forked child, whose inherited parents are the parent
    /// process's, and through which it may make nothing.
    ///
    /// A safe constructor over a counted parent asks this before its first call; the creator
    /// it answers is the new object's ([`Counted::with_creator`](crate::Counted::with_creator)),
    /// so the process is read once.
    #[must_use]
    pub fn over<W: World>(w: &W, parents: impl IntoIterator<Item = Self>) -> Option<Self> {
        let here = Self::of(w);
        parents
            .into_iter()
            .all(|parent| parent.is(&here))
            .then_some(here)
    }

    /// Whether `self` and `other` are one process: the pids are equal, and so are the
    /// identities where both have one.
    fn is(&self, other: &Self) -> bool {
        self.pid == other.pid
            && match (self.identity, other.identity) {
                (Some(one), Some(two)) => one == two,
                _ => true,
            }
    }

    /// Whether the calling process has the creator's pid: one `getpid`, for a check on a path
    /// that runs per use. It tells a forked child from its parent in one pid namespace; the
    /// first process of a nested namespace whose parent was the first of its own passes it, which
    /// [`is_current`](Self::is_current) and [`over`](Self::over) refuse.
    #[must_use]
    pub fn has_current_pid<W: World>(&self, w: &W) -> bool {
        w.os().getpid() == self.pid
    }

    /// Whether the calling process is the creator: `false` in a forked child, whose owner's drop
    /// must make no call.
    #[must_use]
    pub fn is_current<W: World>(&self, w: &W) -> bool {
        let pid = w.os().getpid();
        if pid != self.pid {
            return false;
        }
        match (self.identity, identity(w)) {
            (Some(made), Some(now)) => made == now,
            // Without both identities the equal pid decides: the one process it can then be
            // wrong about is the first of a nested pid namespace, whose parent was the first
            // of its own.
            _ => true,
        }
    }
}

/// The calling process's identity, or `None` where the world cannot answer it.
fn identity<W: World>(w: &W) -> Option<ProcessIdentity> {
    // Miri offers no `pidfd_open`: the pid alone decides there, so the logic above runs under
    // it.
    if cfg!(miri) {
        return None;
    }
    w.os().self_identity().ok()
}

#[cfg(test)]
mod tests {
    use worldports::{Pid, ProcessIdentity};
    use worldports_host::Host;

    use super::Creator;

    fn creator(pid: i32, inode: Option<u64>) -> Creator {
        Creator {
            pid: Pid::from_raw(pid).expect("a positive pid"),
            identity: inode.map(ProcessIdentity::new),
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri offers no pidfd_open")]
    fn the_calling_process_is_its_own_creator_and_has_an_identity() {
        let w = Host;
        let creator = Creator::of(&w);
        assert!(creator.is_current(&w));
        assert!(creator.identity.is_some(), "a 7.0 host answers it");
        assert_eq!(Creator::of(&w), creator);
    }

    #[test]
    fn another_pid_is_not_the_creator() {
        let w = Host;
        let mut other = Creator::of(&w);
        other.pid = Pid::from_raw(other.pid.as_raw() + 1).expect("a pid above another is positive");
        assert!(!other.is_current(&w));
    }

    #[test]
    fn one_process_is_an_equal_pid_and_any_identity_both_readings_have() {
        assert!(creator(7, Some(70)).is(&creator(7, Some(70))));
        assert!(
            !creator(7, Some(70)).is(&creator(7, Some(71))),
            "pid 1 of two namespaces"
        );
        assert!(!creator(7, Some(70)).is(&creator(8, Some(70))));
        assert!(
            creator(7, None).is(&creator(7, Some(70))),
            "one reading without: the pid decides"
        );
        assert!(!creator(7, None).is(&creator(8, None)));
    }

    #[test]
    fn an_object_is_made_over_parents_only_by_the_process_that_made_them() {
        let w = Host;
        let here = Creator::of(&w);
        assert_eq!(Creator::over(&w, []), Some(here));
        assert_eq!(Creator::over(&w, [here, here]), Some(here));
        let mut forked_from = here;
        forked_from.pid =
            Pid::from_raw(here.pid.as_raw() + 1).expect("a pid above another is positive");
        assert_eq!(Creator::over(&w, [here, forked_from]), None);
    }
}
