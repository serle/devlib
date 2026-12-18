//! The calls devlib makes itself while a library opens are world calls: a test's world is told
//! each one, counts it, and may refuse one whose declaration lists a failure to ask for.

use std::num::NonZeroI32;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use devlib::__private::fixtures::{self as fx, fxgetter_calls, fxwatched_calls, harness};
use devlib::{LoadError, Version};
use worldports::{Verdict, WorldCell};
use worldports_host::{Ended, Observer, TypedCall, observed};

/// Counts `FxWatched`'s version call as it enters and as it leaves, and refuses it with
/// `refuse` where that names a failure.
#[derive(Default)]
struct Watch {
    refuse: Option<&'static str>,
    entered: AtomicU32,
    succeeded: AtomicU32,
}

impl Observer for Watch {
    fn enter(&self, call: &TypedCall<'_>) -> Verdict {
        if !call.is::<fxwatched_calls::fxtick_version>() {
            return Verdict::Run;
        }
        self.entered.fetch_add(1, Ordering::Relaxed);
        self.refuse.map_or(Verdict::Run, |name| call.refusal(name))
    }

    fn leave(&self, call: &TypedCall<'_>, end: Ended) {
        if call.is::<fxwatched_calls::fxtick_version>() && end == Ended::Ok {
            self.succeeded.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[test]
fn one_opening_makes_the_version_call_once() {
    let watch = Arc::new(Watch::default());
    let w = observed! { observer: watch.clone() };
    let bound = fx::FxWatched::open(&w).expect("libfxtick meets its floor");
    assert_eq!(bound.version(), Version::number(10200));
    let again = fx::FxWatched::open(&w).expect("the same binding");
    assert!(core::ptr::eq(bound, again), "one binding per world");
    assert_eq!(
        watch.entered.load(Ordering::Relaxed),
        1,
        "the world was told the version call, once: the second open made none"
    );
    assert_eq!(watch.succeeded.load(Ordering::Relaxed), 1);
}

#[test]
fn a_refused_version_call_is_a_failed_open_that_says_why() {
    let watch = Arc::new(Watch {
        refuse: Some("ENOMEM"),
        ..Watch::default()
    });
    let w = observed! { observer: watch.clone() };
    let refused = LoadError::CallFailed {
        library: "FxWatched",
        entry: "fxwatched.fxtick_version",
        code: NonZeroI32::new(12).expect("ENOMEM"),
        name: Some("ENOMEM"),
    };
    assert_eq!(fx::FxWatched::open(&w).err(), Some(refused));
    assert_eq!(
        refused.to_string(),
        "FxWatched: fxwatched.fxtick_version failed: ENOMEM (12)"
    );
    // The refusal is the world's answer for the library from then on, as any other is.
    assert_eq!(fx::FxWatched::open(&w).err(), Some(refused));
    assert_eq!(watch.entered.load(Ordering::Relaxed), 1);
    assert_eq!(
        watch.succeeded.load(Ordering::Relaxed),
        0,
        "the function itself was never called"
    );
}

#[test]
fn a_report_that_is_first_to_open_a_library_has_its_version_call_counted() {
    let watch = Arc::new(Watch::default());
    let w = observed! { observer: watch.clone() };
    let report = devlib::report::<(fx::FxWatched, fx::FxAbsent)>(&w);
    let watched = report
        .iter()
        .find(|s| s.library() == "FxWatched")
        .expect("the report was given it");
    assert_eq!(watched.outcome(), Ok(()));
    assert!(
        watched.to_string().contains("found 10200"),
        "the version the call read: {watched}"
    );
    assert_eq!(
        watch.entered.load(Ordering::Relaxed),
        1,
        "the report opened the library, and the world was told its version call"
    );
    assert_eq!(watch.succeeded.load(Ordering::Relaxed), 1);
    // The report's binding is the world's: a later open, and a later status, make no call.
    let bound = fx::FxWatched::open(&w).expect("the binding the report made");
    assert_eq!(bound.version(), Version::number(10200));
    assert_eq!(devlib::status::<fx::FxWatched>(&w).outcome(), Ok(()));
    assert_eq!(watch.entered.load(Ordering::Relaxed), 1);
}

#[test]
fn a_refused_version_call_is_the_librarys_failure_in_the_report_with_its_reason() {
    let watch = Arc::new(Watch {
        refuse: Some("ENOMEM"),
        ..Watch::default()
    });
    let w = observed! { observer: watch.clone() };
    let status = devlib::status::<fx::FxWatched>(&w);
    assert_eq!(
        status.outcome(),
        Err(LoadError::CallFailed {
            library: "FxWatched",
            entry: "fxwatched.fxtick_version",
            code: NonZeroI32::new(12).expect("ENOMEM"),
            name: Some("ENOMEM"),
        })
    );
    assert_eq!(
        status.to_string().lines().next(),
        Some("libfxtick.so.1    found unknown   fxwatched.fxtick_version failed: ENOMEM (12)")
    );
    assert_eq!(watch.entered.load(Ordering::Relaxed), 1);
    assert_eq!(
        watch.succeeded.load(Ordering::Relaxed),
        0,
        "the function itself was never called"
    );
    // The refusal is the world's answer for the library: the open after the report has it.
    assert_eq!(fx::FxWatched::open(&w).err(), status.outcome().err());
    assert_eq!(watch.entered.load(Ordering::Relaxed), 1);
}

/// Counts `FxGetter`'s getter as it is asked.
#[derive(Default)]
struct Asked(AtomicU32);

impl Observer for Asked {
    fn enter(&self, call: &TypedCall<'_>) -> Verdict {
        if call.is::<fxgetter_calls::fxgpa_get>() {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
        Verdict::Run
    }
}

#[test]
fn a_getter_is_asked_through_the_world_once_per_entry() {
    static RESOLVED: WorldCell<AtomicBool> = WorldCell::new();
    let asked = Arc::new(Asked::default());
    let w = observed! { observer: asked.clone() };
    let entries = harness::resolve::<fx::FxGetter>(
        &w,
        &[],
        Some(Version::number(100)),
        &[("fxgpa_ctx", &[])],
        &RESOLVED,
    )
    .expect("the entry of 100");
    assert_eq!(entries.len(), 1);
    assert_eq!(asked.0.load(Ordering::Relaxed), 1);
}
