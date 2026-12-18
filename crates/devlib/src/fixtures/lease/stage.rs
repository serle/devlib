//! A layer above: it carries the device's delivery shape in its own type and chooses nothing.
//! Its operations exist per shape; code that wants either shape bounds on `Completes`.

use core::marker::PhantomData;

use super::pair::{Pair, Within};
use crate::lease::{Completes, Dispatches, Inline, Polled, Status, SubmitError, Yields};

/// A stage over any device. `D` defaults to the device's own shape, so the stage's type says
/// which shape the consumer has, and the stage never picks one.
pub struct Blocks<P: Completes, D = <P as Completes>::Delivery> {
    device: P,
    turns: u64,
    shape: PhantomData<D>,
}

impl<P: Completes> Blocks<P> {
    /// A stage over `device`, in the device's own shape.
    pub fn new(device: P) -> Self {
        Self {
            device,
            turns: 0,
            shape: PhantomData,
        }
    }
    /// Common to every shape.
    pub fn in_flight(&self) -> u32 {
        self.device.outstanding()
    }
    /// How many turns were made.
    pub fn turns(&self) -> u64 {
        self.turns
    }
    /// The device, for its own submits.
    pub fn device(&mut self) -> &mut P {
        &mut self.device
    }
    /// Gives the device back.
    pub fn into_device(self) -> P {
        self.device
    }
}

/// The stage's turn where the device is inline.
impl<H, P: Dispatches<(), H>> Blocks<P, Inline<H>> {
    /// One turn: the handler runs inside it.
    pub fn turn(&mut self, handler: &mut H) -> i32 {
        self.turns += 1;
        // SAFETY: the mock asks nothing of its caller.
        unsafe { self.device.dispatch(&(), handler) }
    }
}

/// The stage's turn where the device is polled.
impl<P: Yields<()>> Blocks<P, Polled> {
    /// One turn: the device is polled, and nothing of the consumer's runs.
    pub fn turn(&mut self) -> i32 {
        self.turns += 1;
        // SAFETY: the mock asks nothing of its caller.
        unsafe { self.device.poll(&()) }
    }
    /// The oldest completion not yet taken.
    #[expect(
        clippy::should_implement_trait,
        reason = "polled between takes: no iterator"
    )]
    pub fn next(&mut self) -> Option<(P::Lent, P::Status)> {
        self.device.next()
    }
}

/// The stage's write over the mock pair, per shape.
impl<T, H, const N: usize> Blocks<Pair<'_, T, Inline<H>, N>, Inline<H>>
where
    H: FnMut(T, Status, &mut Within<'_, T, N>),
{
    /// Lends `lent` to the device; a dispatch point, so it takes the handler.
    ///
    /// # Errors
    ///
    /// As the pair's `read`.
    pub fn write(&mut self, lent: T, handler: &mut H) -> Result<(), SubmitError<T>> {
        self.device.read(lent, handler)
    }
}

impl<T, const N: usize> Blocks<Pair<'_, T, Polled, N>, Polled> {
    /// Lends `lent` to the device.
    ///
    /// # Errors
    ///
    /// As the pair's `read`.
    pub fn write(&mut self, lent: T) -> Result<(), SubmitError<T>> {
        self.device.read(lent)
    }
}
