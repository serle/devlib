//! What became of every lease of a table: [`Ledger`], and the completion record [`Status`].

/// A completion's status where the library gives one number: 0, or the library's code.
///
/// An owner whose library gives more (a status word, a length) names its own
/// record as its table's third parameter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status(pub i32);

impl Status {
    /// Whether the number is 0.
    #[must_use]
    pub const fn is_ok(self) -> bool {
        self.0 == 0
    }
}

/// What happened to every lease of a table.
///
/// `lent == returned + refused_back + abandoned + out` at every moment a caller can read it.
/// A test of an owner asserts it at the end: `returned == lent`, and `stray`, `abandoned` and
/// `undeclared` all 0.
///
/// `out` and `undeclared` are always kept. The other counters are kept in builds with debug
/// assertions and in builds with the core's feature `ledger`, and read 0 elsewhere:
/// [`COUNTED`](Self::COUNTED) says which this build is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ledger {
    /// Leases started: a submit took the value.
    pub lent: u64,
    /// Handed to the consumer with a status: a handler ran, or a completion was taken.
    pub returned: u64,
    /// Handed back by a submit the library refused.
    pub refused_back: u64,
    /// Reclaimed by the owner's end without reaching the consumer: never completed, or
    /// completed and not delivered (no handler at a drop, a poisoned owner, a queue not
    /// drained).
    pub abandoned: u64,
    /// A callback or a key that named no lease that is out: a second completion, a stale key.
    pub stray: u64,
    /// A callback that arrived outside every declared dispatch point of the owner.
    pub undeclared: u64,
    /// A drop of the owner inside one of its own dispatch points, refused.
    pub refused_drops: u64,
    /// Still with the device.
    pub out: u32,
}

impl Ledger {
    /// Whether this build keeps every counter (debug assertions, or the feature `ledger`).
    pub const COUNTED: bool = cfg!(any(debug_assertions, feature = "ledger"));

    /// Whether every lease that was started reached the consumer exactly once, and nothing
    /// else happened: nothing out, abandoned, stray or undeclared. In a build that does not
    /// keep the counters it reads the two that are always kept.
    #[must_use]
    pub const fn is_clean(&self) -> bool {
        self.out == 0
            && self.undeclared == 0
            && self.abandoned == 0
            && self.stray == 0
            && self.returned + self.refused_back == self.lent
    }
}
