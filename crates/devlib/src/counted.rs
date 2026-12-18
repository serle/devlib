//! Counted parents: [`Counted`], over a family's object that knows its own [`Undo`].
//!
//! A parent is what other objects of a library are made from: an open device, a protection
//! domain, a context, the environment of a whole library. Each child holds one count of its
//! parent, so the parent's undo runs only once its last count is gone, whatever order the
//! program drops them in, and no child carries its parent's lifetime. The count is paid when a
//! child is made and when it is dropped, never per message.
//!
//! A counted object records the process that made it ([`Creator`]). Dropped in another (a
//! forked child, which shares the parent process's descriptors) it undoes nothing: the object
//! is the parent process's, and is leaked here.
//!
//! The world is told of each leak, so a test can fail for one.
//!
//! A leaked object keeps what it holds. An object whose undo fails, or is skipped, may still
//! be live in its library, so the counts it holds of its parents are never given back: its
//! parents then outlive it for the life of the process, and are never undone under it.

use core::fmt;
use core::mem::ManuallyDrop;
use core::ops::Deref;
use std::sync::Arc;

use worldports::{Os, World};

use crate::Creator;

/// A family's object that a [`Counted`] owns: what its last count's drop undoes.
pub trait Undo: Send + Sync {
    /// The world the object's calls are made in.
    type World: World;

    /// What the object is, as its library names it (`"ibv_qp"`): the name a leak of one is
    /// reported by.
    const WHAT: &'static str;

    /// The world, for the creator check before the undo.
    fn world(&self) -> &Self::World;

    /// Undoes the object, through the family's `always()` view: told to the world, never
    /// refused. Called at most once, in the process that made it, when the last count goes.
    ///
    /// It answers [`Undone::Refused`] where the call failed and [`Undone::Kept`] where none was
    /// made, so the object may still be live: the value is then never dropped, the counts it
    /// holds of its parents are kept for the life of the process, and the world is told
    /// (`Os::report_leak`).
    fn undo(&mut self) -> Undone;
}

/// What an [`Undo::undo`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Undone {
    /// The object is gone: the value is dropped, and with it the counts it holds.
    Done,
    /// The call failed with this code: the object is leaked, with every count it holds.
    Refused(i64),
    /// No call was made, for this reason: the object is leaked as well.
    Kept(&'static str),
}

impl Undone {
    /// What a call that answers 0 where it succeeded, and `code` otherwise, left:
    /// [`Done`](Self::Done) or [`Refused`](Self::Refused).
    #[must_use]
    pub fn by_code(code: impl Into<i64>) -> Self {
        match code.into() {
            0 => Self::Done,
            code => Self::Refused(code),
        }
    }
}

/// An owned, counted object of a library: cloning adds a count; the last count's drop undoes
/// it ([`Undo::undo`]), in the process that made it only.
///
/// `Deref` reads the object. A family wraps one in its own owner type, whose constructors make
/// the object and whose explicit end ([`end`](Self::end)) can fail.
///
/// The creator check costs `getpid` and the world's `self_identity` (four calls into the kernel)
/// when the object is counted and again when its last count goes, never per use.
pub struct Counted<T: Undo> {
    held: Arc<Held<T>>,
}

struct Held<T: Undo> {
    /// Dropped only once the object is undone: a leaked object keeps its parents' counts.
    value: ManuallyDrop<T>,
    creator: Creator,
    /// Set once the object is ended by [`Counted::end`], or while its undo runs: the drop then
    /// makes no call.
    ended: bool,
}

/// Why [`Counted::end`] did not end the object; the counted value comes back beside it.
#[derive(Debug)]
pub enum EndRefusal<E> {
    /// Another count is held: a child, or a clone.
    Shared,
    /// The calling process did not make the object: a forked child, where no call is made.
    Forked,
    /// The family's undo failed: the object is still live.
    Failed(E),
}

impl<T: Undo> Counted<T> {
    /// Counts `value`, made just now by the calling process.
    #[must_use]
    pub fn new(value: T) -> Self {
        let creator = Creator::of(value.world());
        Self::with_creator(value, creator)
    }

    /// Counts `value`, made just now by `creator`, the calling process as
    /// [`Creator::over`] answered it.
    #[must_use]
    pub fn with_creator(value: T, creator: Creator) -> Self {
        Self {
            held: Arc::new(Held {
                value: ManuallyDrop::new(value),
                creator,
                ended: false,
            }),
        }
    }

    /// How many counts are held, this one included.
    #[must_use]
    pub fn counts(&self) -> usize {
        Arc::strong_count(&self.held)
    }

    /// The process that made the object.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.held.creator
    }

    /// Ends the object now through `undo`, a call that may fail, if this is its last count
    /// and the calling process made it.
    ///
    /// The drop's undo is given up before `undo` runs, so a panic inside it leaks the object,
    /// with its parents' counts, rather than undoing it twice.
    ///
    /// # Errors
    ///
    /// [`EndRefusal`] with this count back: `Shared` while another count is held, `Forked` in
    /// another process (no call is made), or `Failed` with `undo`'s error.
    pub fn end<E>(
        self,
        undo: impl FnOnce(&mut T) -> Result<(), E>,
    ) -> Result<(), (Self, EndRefusal<E>)> {
        let mut held = match Arc::try_unwrap(self.held) {
            Ok(held) => held,
            Err(held) => return Err((Self { held }, EndRefusal::Shared)),
        };
        if !held.creator.is_current(held.value.world()) {
            return Err((Self::rewrap(held), EndRefusal::Forked));
        }
        held.ended = true;
        match undo(&mut held.value) {
            Ok(()) => {
                // SAFETY: the object is undone; the value is dropped once, here, and `held`
                // makes no further use of it (`ended` is set).
                unsafe { ManuallyDrop::drop(&mut held.value) };
                Ok(())
            }
            Err(e) => {
                held.ended = false;
                Err((Self::rewrap(held), EndRefusal::Failed(e)))
            }
        }
    }

    fn rewrap(held: Held<T>) -> Self {
        Self {
            held: Arc::new(held),
        }
    }
}

impl<T: Undo> Clone for Counted<T> {
    /// Adds a count: one atomic increment.
    fn clone(&self) -> Self {
        Self {
            held: Arc::clone(&self.held),
        }
    }
}

impl<T: Undo> Deref for Counted<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.held.value
    }
}

impl<T: Undo> Drop for Held<T> {
    fn drop(&mut self) {
        // The value is already dropped, or an end's undo panicked and it is kept.
        if self.ended {
            return;
        }
        let undone = if self.creator.is_current(self.value.world()) {
            self.ended = true;
            self.value.undo()
        } else {
            Undone::Kept("another process made it")
        };
        let world = self.value.world();
        match undone {
            // SAFETY: the object is undone, and this is the value's last use.
            Undone::Done => unsafe { ManuallyDrop::drop(&mut self.value) },
            Undone::Refused(code) => {
                let why = format_args!("its undo failed: {code}");
                world.os().report_leak(T::WHAT, why);
            }
            Undone::Kept(why) => world.os().report_leak(T::WHAT, format_args!("{why}")),
        }
    }
}

impl<T: Undo> fmt::Debug for Counted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Counted")
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use worldports_host::Host;

    use super::{Counted, EndRefusal, Undo, Undone};

    /// An object whose undo counts itself, with a parent it holds a count of; one made with
    /// `leaks` answers that its undo failed.
    struct Object {
        undone: Arc<AtomicU32>,
        parent: Option<Counted<Object>>,
        leaks: bool,
    }

    impl Undo for Object {
        const WHAT: &str = "test object";
        type World = Host;
        fn world(&self) -> &Host {
            &Host
        }
        fn undo(&mut self) -> Undone {
            self.undone.fetch_add(1, Ordering::Relaxed);
            if self.leaks {
                Undone::Refused(-16)
            } else {
                Undone::Done
            }
        }
    }

    fn object(undone: &Arc<AtomicU32>, parent: Option<&Counted<Object>>) -> Counted<Object> {
        Counted::new(Object {
            undone: Arc::clone(undone),
            parent: parent.cloned(),
            leaks: false,
        })
    }

    #[test]
    fn a_child_keeps_its_parent_past_the_parents_own_handle() {
        let parent_undone = Arc::new(AtomicU32::new(0));
        let child_undone = Arc::new(AtomicU32::new(0));
        let parent = object(&parent_undone, None);
        let child = object(&child_undone, Some(&parent));
        assert_eq!(parent.counts(), 2);
        drop(parent);
        assert_eq!(
            parent_undone.load(Ordering::Relaxed),
            0,
            "the child holds it"
        );
        assert!(child.parent.is_some());
        drop(child);
        assert_eq!(child_undone.load(Ordering::Relaxed), 1);
        assert_eq!(
            parent_undone.load(Ordering::Relaxed),
            1,
            "after its last child"
        );
    }

    #[test]
    fn end_refuses_while_shared_and_undoes_once_when_last() {
        let undone = Arc::new(AtomicU32::new(0));
        let one = object(&undone, None);
        let two = one.clone();
        let (one, why) = one.end(|_| Ok::<(), ()>(())).expect_err("two counts");
        assert!(matches!(why, EndRefusal::Shared));
        drop(two);
        one.end(|o| {
            assert_eq!(o.undo(), Undone::Done);
            Ok::<(), ()>(())
        })
        .expect("the last count");
        assert_eq!(
            undone.load(Ordering::Relaxed),
            1,
            "the drop made no second undo"
        );
    }

    #[test]
    fn a_failed_end_hands_the_count_back_and_its_drop_still_undoes() {
        let undone = Arc::new(AtomicU32::new(0));
        let one = object(&undone, None);
        let (one, why) = one.end(|_| Err(7)).expect_err("the undo failed");
        assert!(matches!(why, EndRefusal::Failed(7)));
        assert_eq!(undone.load(Ordering::Relaxed), 0);
        drop(one);
        assert_eq!(undone.load(Ordering::Relaxed), 1);
    }
}
