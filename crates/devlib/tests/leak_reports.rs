//! A counted object that its undo leaves behind is reported to the world, by the name its
//! library has for it and with what stopped the undo; one that is undone is not.

use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use devlib::{Counted, Undo, Undone};
use worldports::{Reach, TypedCall};
use worldports_host::{Host, Kernel, Leaked, RawCall, SiteObserver, SystemClock};

/// A kernel that keeps each leak reported to it.
#[derive(Clone, Default)]
struct Hearing(Arc<Mutex<Vec<String>>>);

impl SiteObserver for Hearing {}

// SAFETY: every call is the real kernel's: this one only listens.
unsafe impl Kernel for Hearing {
    const REACH: Reach = Reach::REAL;
    fn admits_real(&self, _: RawCall) -> bool {
        true
    }
    fn enter(&self, _: &TypedCall<'_>) -> io::Result<()> {
        Ok(())
    }
    fn leak(&self, resource: Leaked<'_>) {
        if let Leaked::Reported { what, why } = resource {
            let mut heard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            heard.push(format!("{what}: {why}"));
        }
    }
}

type Heard = Host<SystemClock, Hearing>;

/// An object whose undo answers what it was made with.
struct Object {
    world: Heard,
    answers: Undone,
}

impl Undo for Object {
    type World = Heard;
    const WHAT: &str = "fx_object";
    fn world(&self) -> &Heard {
        &self.world
    }
    fn undo(&mut self) -> Undone {
        self.answers
    }
}

#[test]
#[cfg_attr(miri, ignore = "leaks on purpose, and asks the kernel who it is")]
fn an_object_its_undo_leaves_behind_is_reported_with_the_reason() {
    let kernel = Hearing::default();
    let world = Heard::with_kernel(kernel.clone());
    for answers in [
        Undone::Done,
        Undone::Refused(-16),
        Undone::Kept("packets of it are out"),
    ] {
        let one = Counted::new(Object {
            world: world.clone(),
            answers,
        });
        drop(one.clone());
        drop(one);
    }
    let heard = kernel.0.lock().unwrap_or_else(PoisonError::into_inner);
    let expected = [
        "fx_object: its undo failed: -16",
        "fx_object: packets of it are out",
    ];
    assert_eq!(*heard, expected);
}
