//! What a catalogue records of the library's calls back into the program and of what a row
//! lends past its return: the row keys `calls_back:`, `lends:` and `dispatches:`, and the
//! block's `dispatchers:`, as a family's tests read them.

/// Where the callback a row hands the library runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunsIn {
    /// Only inside the call it was passed to.
    Call,
    /// Inside any later call of the library, on that call's thread: a function set once for
    /// the process (a logger), that no owner dispatches.
    AnyCall,
    /// At the dispatch points of the owner named: the rows that say `dispatches:` it.
    Owner(&'static str),
    /// On a thread of the library's own.
    LibraryThread,
}

/// How many times the library calls a function a row hands it: the row's `times:`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Times {
    /// Once, whatever becomes of the work it was queued behind.
    Once,
    /// Once, or never: the library drops the call when its owner fails. What the row lent
    /// is then never handed back, and the owner has a way to take it back.
    AtMostOnce,
    /// Many times, until a row removes it.
    Many,
}

/// A row's `calls_back:`: the function it hands the library, and when the library calls it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallsBack {
    /// The argument that is the function, or `argument.field` of a structure argument.
    pub with: &'static str,
    /// The argument the library hands back to it, where there is one.
    pub context: Option<&'static str>,
    /// How many times it runs.
    pub times: Times,
    /// Where it runs.
    pub runs_in: RunsIn,
}

/// What ends a lease.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Until {
    /// The row's own callback.
    CallsBack,
    /// A row hands the context back as data, in the place named.
    Row {
        /// The row.
        row: &'static str,
        /// Where its output carries the context: an argument, or `argument.field`.
        place: &'static str,
    },
}

/// A row's `lends:`: what is the device's from the call's return until the lease ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lends {
    /// The arguments whose memory is lent.
    pub memory: &'static [&'static str],
    /// The argument or field that carries the context, for a library with no callback.
    pub context: Option<&'static str>,
    /// What ends the lease.
    pub until: Until,
    /// Whether a refused call leaves what was lent the caller's.
    pub handed_back: bool,
}

/// Where an owner's completions arrive, as its library delivers them: the catalogue's
/// `delivery:`.
///
/// The variants are named apart from the markers of [`crate::lease`], so that a compiler's
/// message can name a marker by its one word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// `delivery: inline`: the library calls a function on the caller's thread, inside a
    /// dispatch point.
    CallerThread,
    /// `delivery: polled`: the library calls nothing, and the context comes back as data from
    /// a queue.
    Queue,
    /// `delivery: concurrent`: the library calls a function on a thread of its own.
    LibraryThread,
}

/// What the library does with leases still out when their owner is destroyed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtDestroy {
    /// Each callback runs inside the destroy.
    Runs,
    /// The context is never handed back.
    Never,
    /// A callback may still run after the destroy has returned.
    Later,
}

/// One entry of a catalogue's `dispatchers:`: an owner whose callbacks the library runs, or
/// whose leases a row starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dispatcher {
    /// The owner's name.
    pub name: &'static str,
    /// The C types a row is made on when it is this owner's, each by its last word.
    pub handles: &'static [&'static str],
    /// The library's native shape.
    pub delivery: Shape,
    /// What happens to leases still out at the owner's end.
    pub at_destroy: AtDestroy,
    /// The rows legal inside one of its callbacks.
    pub inside: &'static [&'static str],
}
