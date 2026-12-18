//! The observer a family's tests give their world: it counts every call of one family, shows
//! what it was told of each, and refuses the entry a test names.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use worldports::Verdict;
use worldports_host::{Ended, Observer, TypedCall};

/// What the observer saw of one entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// How many calls the world was told of.
    pub entered: u32,
    /// How many of them the library answered with success.
    pub succeeded: u32,
    /// How many it answered with a failure, or that panicked.
    pub failed: u32,
    /// How many were refused: the function itself was never called.
    pub refused: u32,
    /// The code of the last failure the world was told.
    pub code: Option<i32>,
}

impl Seen {
    /// Told once, and it succeeded.
    pub const ONCE: Self = Self {
        entered: 1,
        succeeded: 1,
        failed: 0,
        refused: 0,
        code: None,
    };
    /// Told once and refused: the function itself was never called.
    pub const REFUSED: Self = Self {
        entered: 1,
        succeeded: 0,
        failed: 0,
        refused: 1,
        code: None,
    };
}

/// The entry to refuse and how.
#[derive(Clone, Copy)]
struct Refusal {
    entry: &'static str,
    code: &'static str,
    /// How many of the entry's calls to let through first.
    first: u32,
    /// Whether one call is refused, and the next let through again.
    once: bool,
}

/// Counts every call of one family, and refuses the entry it was last told to with the code
/// beside it. A call that must run is counted, and never refused.
///
/// ```text
/// let watch = Watch::family("cuda");            // counts the entries named `cuda.…`
/// let w = observed! { observer: watch.clone() };
/// watch.refuse("cuda.cuMemAlloc_v2", "OUT_OF_MEMORY");
/// …
/// assert_eq!(watch.of("cuda.cuMemAlloc_v2"), Seen::REFUSED);
/// ```
pub struct Watch {
    /// Each family's name and a full stop: what an entry counted starts with.
    prefixes: Vec<String>,
    refuse: Mutex<Option<Refusal>>,
    /// The entry whose next call panics as the world is told of it.
    panic: Mutex<Option<&'static str>>,
    seen: Mutex<BTreeMap<&'static str, Seen>>,
    sites: Mutex<Vec<(&'static str, &'static str)>>,
    lines: Mutex<Vec<String>>,
    order: Mutex<Vec<(&'static str, Option<u64>)>>,
}

fn locked<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Watch {
    /// A watch over the calls of `family` (`"cuda"`, for the entries named `cuda.…`), which
    /// refuses nothing yet.
    #[must_use]
    pub fn family(family: &str) -> Arc<Self> {
        Self::families(&[family])
    }

    /// A watch over the calls of each of `families`, among them the world's own
    /// (`&["net", "os"]`), for a crate whose calls are the world's.
    #[must_use]
    pub fn families(families: &[&str]) -> Arc<Self> {
        Arc::new(Self {
            prefixes: families.iter().map(|family| format!("{family}.")).collect(),
            refuse: Mutex::default(),
            panic: Mutex::default(),
            seen: Mutex::default(),
            sites: Mutex::default(),
            lines: Mutex::default(),
            order: Mutex::default(),
        })
    }

    /// From now on, refuses every call of `entry` with `code`.
    pub fn refuse(&self, entry: &'static str, code: &'static str) {
        self.refuse_after(entry, code, 0);
    }

    /// Lets `entry` through `first` times, and from then on refuses it with `code`.
    pub fn refuse_after(&self, entry: &'static str, code: &'static str, first: u32) {
        *locked(&self.refuse) = Some(Refusal {
            entry,
            code,
            first,
            once: false,
        });
    }

    /// Refuses the next call of `entry` with `code`, once.
    pub fn refuse_next(&self, entry: &'static str, code: &'static str) {
        *locked(&self.refuse) = Some(Refusal {
            entry,
            code,
            first: 0,
            once: true,
        });
    }

    /// Panics inside the observer at the next call of `entry`, once.
    pub fn panic_next(&self, entry: &'static str) {
        *locked(&self.panic) = Some(entry);
    }

    /// Forgets every count and the order, and refuses and panics at nothing. The sites and the
    /// lines stay: they are the record of the whole test.
    pub fn reset(&self) {
        *locked(&self.refuse) = None;
        *locked(&self.panic) = None;
        locked(&self.seen).clear();
        locked(&self.order).clear();
    }

    fn note(&self, entry: &'static str, how: impl FnOnce(&mut Seen)) {
        how(locked(&self.seen).entry(entry).or_default());
    }

    /// What was seen of `entry`.
    #[must_use]
    pub fn of(&self, entry: &str) -> Seen {
        locked(&self.seen).get(entry).copied().unwrap_or_default()
    }

    /// Every entry of the family that was told, with what was seen of it.
    #[must_use]
    pub fn all(&self) -> BTreeMap<&'static str, Seen> {
        locked(&self.seen).clone()
    }

    /// How many calls were refused, of any entry.
    #[must_use]
    pub fn refused(&self) -> u32 {
        locked(&self.seen).values().map(|seen| seen.refused).sum()
    }

    /// Each labelled call, as its site and its entry, in the order made.
    #[must_use]
    pub fn sites(&self) -> Vec<(&'static str, &'static str)> {
        locked(&self.sites).clone()
    }

    /// Each call as the observer was shown it on entering: its entry, and its arguments.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        locked(&self.lines).clone()
    }

    /// Every entry entered, in order, with the handle it was made on.
    #[must_use]
    pub fn order(&self) -> Vec<(&'static str, Option<u64>)> {
        locked(&self.order).clone()
    }

    /// Whether `entry` is one this watch counts.
    fn counts(&self, entry: &str) -> bool {
        self.prefixes.iter().any(|of| entry.starts_with(of))
    }

    /// Whether this call is the one to refuse; a refusal that is for once is used up.
    fn refusal_of(&self, entry: &str, must_run: bool) -> Option<&'static str> {
        let mut refuse = locked(&self.refuse);
        let refusal = refuse.as_mut()?;
        // What must run is never refused: a refusal of it would be a panic, not an answer.
        if refusal.entry != entry || must_run {
            return None;
        }
        if refusal.first > 0 {
            refusal.first -= 1;
            return None;
        }
        let code = refusal.code;
        if refusal.once {
            *refuse = None;
        }
        Some(code)
    }
}

impl Observer for Watch {
    fn enter(&self, call: &TypedCall<'_>) -> Verdict {
        let entry = call.entry();
        if !self.counts(entry) {
            return Verdict::Run;
        }
        self.note(entry, |seen| seen.entered += 1);
        locked(&self.lines).push(format!("{call:?}"));
        locked(&self.order).push((entry, call.handle()));
        let panics = {
            let mut panic = locked(&self.panic);
            (*panic == Some(entry)).then(|| panic.take())
        };
        assert!(panics.is_none(), "the observer panics at {entry}");
        match self.refusal_of(entry, call.must_run()) {
            Some(code) => {
                self.note(entry, |seen| seen.refused += 1);
                call.refusal(code)
            }
            None => Verdict::Run,
        }
    }

    fn leave(&self, call: &TypedCall<'_>, end: Ended) {
        let entry = call.entry();
        if self.counts(entry) {
            self.note(entry, |seen| match end {
                Ended::Ok => seen.succeeded += 1,
                Ended::Failed(code) => {
                    seen.failed += 1;
                    seen.code = Some(code.get());
                }
                _ => seen.failed += 1,
            });
        }
    }

    fn enter_site(&self, site: &'static str, entry: &'static str) {
        locked(&self.sites).push((site, entry));
    }
}
