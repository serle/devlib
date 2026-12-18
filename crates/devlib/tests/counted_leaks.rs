//! Counted objects that leak on purpose: a child whose undo fails, or whose end panics, keeps
//! the counts it holds of its parents for good.
//!
//! Its leaks are the point, so Miri's leak check would fail the binary. Under Miri each test
//! returns at once unless `DEVLIB_MIRI_LEAKS` is set, so a plain `cargo miri test -p devlib`
//! passes; the Miri lane runs this file again on its own with the check off:
//!
//! ```text
//! DEVLIB_MIRI_LEAKS=1 MIRIFLAGS="-Zmiri-ignore-leaks -Zmiri-env-forward=DEVLIB_MIRI_LEAKS" \
//!     cargo +nightly miri test -p devlib --test counted_leaks
//! ```

/// Whether this run leaks on purpose: always natively; under Miri only in the lane that
/// turned its leak check off.
fn leaks_allowed() -> bool {
    !cfg!(miri) || std::env::var_os("DEVLIB_MIRI_LEAKS").is_some()
}

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use devlib::{Counted, Undo, Undone};
use worldports_host::Host;

/// An object whose undo counts itself, with a parent it holds a count of; one made with
/// `leaks` answers that its undo failed.
struct Object {
    undone: Arc<AtomicU32>,
    #[expect(dead_code, reason = "held for its count, never read")]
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
fn a_leaked_child_keeps_its_parent_for_good() {
    if !leaks_allowed() {
        return;
    }
    let parent_undone = Arc::new(AtomicU32::new(0));
    let child_undone = Arc::new(AtomicU32::new(0));
    let parent = object(&parent_undone, None);
    let child = Counted::new(Object {
        undone: Arc::clone(&child_undone),
        parent: Some(parent.clone()),
        leaks: true,
    });
    drop(parent);
    drop(child);
    assert_eq!(
        child_undone.load(Ordering::Relaxed),
        1,
        "the child's undo ran"
    );
    assert_eq!(
        parent_undone.load(Ordering::Relaxed),
        0,
        "the leaked child still holds its parent: never undone under it"
    );
}

#[test]
fn a_panic_inside_end_keeps_the_parent() {
    if !leaks_allowed() {
        return;
    }
    let parent_undone = Arc::new(AtomicU32::new(0));
    let parent = object(&parent_undone, None);
    let child = object(&Arc::new(AtomicU32::new(0)), Some(&parent));
    drop(parent);
    let caught = catch_unwind(AssertUnwindSafe(|| {
        let _ = child.end(|_| -> Result<(), ()> { panic!("inside the undo") });
    }));
    assert!(caught.is_err());
    assert_eq!(parent_undone.load(Ordering::Relaxed), 0);
}

#[test]
fn a_panic_inside_end_leaks_rather_than_undoing_twice() {
    if !leaks_allowed() {
        return;
    }
    let undone = Arc::new(AtomicU32::new(0));
    let one = object(&undone, None);
    let caught = catch_unwind(AssertUnwindSafe(|| {
        let _ = one.end(|_| -> Result<(), ()> { panic!("inside the undo") });
    }));
    assert!(caught.is_err());
    assert_eq!(undone.load(Ordering::Relaxed), 0, "leaked, never undone");
}
