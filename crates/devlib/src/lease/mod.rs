//! Leases: what is lent to a device until its completion comes back, and how the completion
//! reaches the program.
//!
//! Some terms. A **callback** is a function the program hands a library, for the library to
//! call later. A **completion** is the library telling the program that one operation has
//! ended. A **dispatch point** is a call the program makes during which the library may run
//! the program's callbacks. A **lease** is "lent to the device until completed": from the
//! moment a submit succeeds until the completion arrives, the buffer is the device's.
//!
//! The pieces:
//!
//! - [`Leases`] is the custody table, a fixed table of `N` slots, made by the caller and
//!   owned by the family's owner it is given to. A submit moves the lent
//!   value into a slot; the slot's address (or its index and generation, for a library that
//!   carries a number) is the word the library hands back; the completion moves the value
//!   out, once. [`Ledger`] counts what became of each.
//! - [`Delivery`] is how completions reach the consumer, a fact of the owner's type:
//!   [`Inline`] (a handler inside a dispatch call), [`Polled`] (taken from a queue) or
//!   [`Concurrent`] (a handler on a thread of the library's). [`Completes`],
//!   [`Dispatches`], [`Yields`] and [`Turns`] are what a layer above bounds on.
//! - [`Door`] is what a family's owner holds of the table, [`arrived`] and [`queued`] are
//!   what its trampolines call, and [`Delivers`] is how it names its handler. [`Anchor`] is
//!   a word of the owner's own at an address its trampolines can keep. A consumer meets
//!   these only through a family's owner.
//! - [`SharedLeases`] and [`SharedDoor`] are the same for a library that completes on a
//!   thread of its own: the storage is `'static` and shared with that thread, and
//!   [`arrived_concurrent`] and [`queued_concurrent`] are what its trampolines call.
//!
//! # Rules
//!
//! - **A lease is a move.** What is lent is moved into the table, so safe code cannot name a buffer
//!   the device is writing. The completion moves it out, once; a submit that is refused, or finds
//!   the table full, hands it back in its error ([`SubmitError`]).
//! - **The shape is the owner's type.** An owner starts in its library's own shape, and a program
//!   asks for another by name. From a handler to [`Polled`] is one way: the functions the library
//!   already holds were written for the first handler's type.
//! - **A dispatch call borrows the owner exclusively and is given the handler.** The handler may
//!   borrow locals, and cannot drop, move or re-enter its owner.
//! - **A handler's panic does not cross the library.** It is caught at the callback, the owner
//!   refuses further submits, and the panic resumes when the library has returned (on a library's
//!   thread, at the consumer's next call). With `panic = "abort"` it aborts.
//! - **A drop never runs a handler.** An owner dropped with work out takes the work back, drops
//!   each lent value and counts it as abandoned; its `close` delivers them instead. An owner that
//!   is forgotten leaks its table and what was lent, since the library may still write there.
//!
//! # Cost
//!
//! The table is allocated once, when it is made. A lease and its completion allocate nothing and
//! take no lock, and the handler is called directly. Measured with SPDK 26.01 on one x86-64
//! machine under load, over a read that takes about 100 ns by hand: 10 to 25 ns more.
//!
//! This module uses nothing of the rest of the crate.

mod anchor;
mod delivery;
mod door;
mod ended;
mod ledger;
mod shared;
mod table;

pub use anchor::Anchor;
pub use delivery::{
    Completes, Concurrent, Delivery, Dispatches, Inline, Polled, SubmitError, Turns, Yields,
};
pub use door::{Delivers, Door, Inside, Lease, arrived, handle_of, queued, slot_of};
pub use ended::Ended;
pub use ledger::{Ledger, Status};
pub use shared::{SharedDoor, SharedLeases, arrived_concurrent, queued_concurrent};
pub use table::Leases;
