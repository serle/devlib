//! How one party tells a device there is work in a queue: the [`Doorbell`].
//!
//! A queue in shared memory has two words of its own. Its **record** says how far the queue is
//! filled. Its **doorbell** is the one store that makes the device look. What differs between
//! devices, and between the parties that ring them, is not the stores but how the earlier
//! stores are made visible first. So the trait owns the ordering, and there is one
//! implementation per way of ringing:
//!
//! | | who rings, and what | `record` | `ring` |
//! |---|---|---|---|
//! | [`WriteCombining`] | a CPU, a register in write-combining memory (ConnectX's `BlueFlame`) | release store | `sfence`, release store, `sfence` |
//! | [`Memory`] | a CPU, a word in ordinary memory | release store | release store |
//!
//! The crate is `no_std` and has no dependency, so that a device's own code (a GPU kernel)
//! can ring a queue with the routine the host uses.

#![no_std]

mod doorbell;
#[cfg(target_arch = "x86_64")]
mod write_combining;

pub use doorbell::{Doorbell, Memory};
#[cfg(target_arch = "x86_64")]
pub use write_combining::WriteCombining;
