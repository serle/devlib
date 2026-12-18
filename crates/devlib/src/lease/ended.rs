//! Whose word ended a lent value's request: [`Ended`].

/// Whose word a completion is: the device's, or the library's made with none.
///
/// A value lent to a device may be used again only once the device can no longer reach it.
/// Only the first four say so; a [`Synthesized`](Self::Synthesized) completion was made by the
/// library (a failed or removed device, a queue freed in software), and the device may still
/// reach what the request named. Each family says which of its statuses are which.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ended {
    /// The device wrote it: the request ran, or failed where the device saw it fail.
    Device,
    /// The device flushed it after its queue went to an error state: the request ended without
    /// a successful completion, and the device no longer holds it. It may have run in part: a
    /// flushed receive may hold bytes the device already placed, so its buffer's contents are
    /// not the ones it was posted with, and a flushed send or write may have reached the far
    /// end, in whole or in part. On an RDMA queue pair broken by an error completion, the
    /// flushes follow that first error; one moved to the error state otherwise (by the
    /// program, or by a fatal async event) shows only flushes.
    Flushed,
    /// A destroy of the queue the device acknowledged ended it: the acknowledgement is the
    /// device's word for every request that queue owned (each family names its exceptions).
    DestroyAcked,
    /// A reset of the device ended it, after the device was read to be quiet (an NVMe
    /// controller's `CSTS.RDY = 0`): no request of any of its queues moves data past that read.
    /// The library made the completion itself, but the reset is the device's word for every
    /// request submitted before it began.
    Reset,
    /// The library made it with no word from the device.
    Synthesized,
}

impl Ended {
    /// Whether the device can no longer reach what the request named: true for every origin
    /// but [`Synthesized`](Self::Synthesized).
    #[must_use]
    pub const fn is_device_word(self) -> bool {
        !matches!(self, Self::Synthesized)
    }
}
