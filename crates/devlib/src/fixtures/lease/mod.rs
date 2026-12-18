//! A mock library and the owners over it that the lease tests drive: what a family writes
//! over [`crate::lease`], with nothing of a real library in it.
//!
//! [`Pair`] is an owner of a callback library (its native shape is inline), [`Wq`] one of a
//! polled library whose context is a number, and [`Blocks`] a layer above that carries its
//! device's shape.

pub mod mock;
mod pair;
mod stage;
mod verbs;

pub use pair::{Controller, Pair, Within};
pub use stage::Blocks;
pub use verbs::Wq;
