//! How an owner's completions reach the consumer: a fact of the owner's type.
//!
//! The three markers answer "when does my handler run": [`Inline`] with my call, [`Polled`]
//! never (I take completions when I choose), [`Concurrent`] at the same time as me, on a
//! thread of the library's. A family's owner is made in its library's native shape; the other
//! shape is an adapter the consumer asks for by name (`into_polled`, `into_inline`). Nothing
//! here or in a family picks a shape for the consumer.

use core::fmt;
use core::marker::PhantomData;

mod sealed {
    pub trait Sealed {}
}

/// How an owner's completions reach the consumer. Sealed: the three shapes are [`Inline`],
/// [`Polled`] and [`Concurrent`].
pub trait Delivery: sealed::Sealed {}

/// Completions run a handler of type `H` inside a dispatch call, on the caller's thread.
pub struct Inline<H>(PhantomData<fn(H)>);

/// Completions wait until the consumer takes them; no code of the consumer's runs inside the
/// library.
pub struct Polled(());

/// Completions run a handler of type `H` on a thread of the library's own, concurrently with
/// the consumer.
pub struct Concurrent<H>(PhantomData<fn(H)>);

impl<H> sealed::Sealed for Inline<H> {}
impl sealed::Sealed for Polled {}
impl<H> sealed::Sealed for Concurrent<H> {}
impl<H> Delivery for Inline<H> {}
impl Delivery for Polled {}
impl<H> Delivery for Concurrent<H> {}

impl<H> fmt::Debug for Inline<H> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Inline")
    }
}

impl fmt::Debug for Polled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Polled")
    }
}

impl<H> fmt::Debug for Concurrent<H> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Concurrent")
    }
}

/// An owner that produces completions. `Delivery` is its shape, a fact of the type, so a
/// layer above carries it (`struct Stage<P: Completes, D = <P as Completes>::Delivery>`) and
/// chooses nothing.
pub trait Completes {
    /// What a submit lends and a completion gives back.
    type Lent;
    /// The completion record that comes back with it.
    type Status;
    /// How completions reach the consumer.
    type Delivery: Delivery;
    /// How many leases are with the device.
    fn outstanding(&self) -> u32;
}

/// The dispatch point of an inline owner, over the library table `L`: the handler runs
/// inside the call.
pub trait Dispatches<L, H>: Completes<Delivery = Inline<H>> {
    /// One poll of the device. `handler` runs once for each completion, inside this call. It
    /// answers what the library's poll did: how many, or the library's failure below 0.
    ///
    /// # Safety
    ///
    /// As the owner's own poll asks: `lib` is of the owner's world, and this thread is the
    /// owner's.
    unsafe fn dispatch(&mut self, lib: &L, handler: &mut H) -> i32;
}

/// The two operations of a polled owner, over the library table `L`: poll the device, then
/// take what came back.
pub trait Yields<L>: Completes<Delivery = Polled> {
    /// One poll of the device. No code of the consumer's runs. It answers what the library's
    /// poll did.
    ///
    /// # Safety
    ///
    /// As the owner's own poll asks.
    unsafe fn poll(&mut self, lib: &L) -> i32;
    /// The oldest completion not yet taken.
    fn next(&mut self) -> Option<(Self::Lent, Self::Status)>;
}

/// One turn of the device, for code written once for every shape.
///
/// Every completion the turn produced is given to `sink` before the call returns. For an
/// inline owner `sink` is the
/// handler and runs inside the library's callback; for a polled one the device is polled and
/// then drained into `sink`.
pub trait Turns<L, K>: Completes {
    /// One turn.
    ///
    /// # Safety
    ///
    /// As the owner's own poll asks.
    unsafe fn turn(&mut self, lib: &L, sink: &mut K) -> i32;
}

/// Why a submit did not take what it was lent. Each variant but [`Spent`](Self::Spent) hands
/// the value back.
#[derive(thiserror::Error)]
pub enum SubmitError<T> {
    /// Every lease slot is taken. For a polled owner: take completions with `next` first.
    #[error("every lease slot of the owner is taken")]
    Full(T),
    /// The library refused, with its code; no completion will come for this submit.
    #[error("the library refused the submit with {code}")]
    Refused {
        /// The library's code, as it answered it.
        code: i32,
        /// What the submit was lent.
        lent: T,
    },
    /// A handler of this owner panicked: the owner takes no more work.
    #[error("a handler of this owner panicked: the owner takes no more work")]
    Poisoned(T),
    /// Refused before any call: this thread is inside a handler of another owner whose
    /// holds the submit's would wait on (another queue pair of the same controller, which a
    /// reset of it waits for). Cross-owner work goes back to the poll loop.
    #[error("refused inside a handler of another owner of the same device")]
    InHandler(T),
    /// The library refused and had already completed the lease: the completion has the value.
    #[error("the library refused the submit with {code} after completing it")]
    Spent {
        /// The library's code, as it answered it.
        code: i32,
    },
}

impl<T> SubmitError<T> {
    /// What the submit was lent, where the refusal hands it back.
    #[must_use]
    pub fn into_lent(self) -> Option<T> {
        match self {
            Self::Full(lent)
            | Self::Refused { lent, .. }
            | Self::Poisoned(lent)
            | Self::InHandler(lent) => Some(lent),
            Self::Spent { .. } => None,
        }
    }

    /// The library's code, where it was the library that refused.
    #[must_use]
    pub const fn code(&self) -> Option<i32> {
        match self {
            Self::Refused { code, .. } | Self::Spent { code } => Some(*code),
            Self::Full(_) | Self::Poisoned(_) | Self::InHandler(_) => None,
        }
    }
}

impl<T> fmt::Debug for SubmitError<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Full(_) => f.write_str("Full"),
            Self::Refused { code, .. } => write!(f, "Refused({code})"),
            Self::Poisoned(_) => f.write_str("Poisoned"),
            Self::InHandler(_) => f.write_str("InHandler"),
            Self::Spent { code } => write!(f, "Spent({code})"),
        }
    }
}
