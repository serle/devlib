//! A ConnectX's send queue and completion queue, driven by the program itself, for devlib.
//!
//! verbs posts a request through a call into libmlx5, which writes it into the pair's send
//! queue and rings the card. The queue is ordinary memory of the program's, and the doorbell a
//! register mapped into it. libmlx5's direct interface (mlx5dv) tells a program where both are,
//! and this crate writes them: a post is a few dozen instructions with no call among them, and
//! a poll reads one byte.
//!
//! The pair, its memory and its receives are verbs' own, made with `devlib-ibverbs`:
//!
//! ```no_run
//! use devlib_ibverbs::{self as verbs, Qp};
//! use devlib_mlx5dv::{self as mlx5dv, Cq, Sq, Wqe};
//! use worldports::World;
//!
//! /// The calls it takes.
//! #[devlib::table(
//!     library = mlx5dv::Mlx5dv,
//!     requires("rdma" = devlib::Version::node("MLX5_1.8")),
//! )]
//! struct Direct {
//!     mlx5dv_is_supported: _,
//!     mlx5dv_init_obj: _,
//! }
//!
//! #[devlib::table(library = verbs::Ibverbs, requires("rdma" = devlib::Version::node("IBVERBS_1.1")))]
//! struct Verbs {
//!     ibv_query_qp: _,
//!     ibv_query_port: _,
//! }
//!
//! /// Takes a connected pair over. `done` is the queue its sends alone complete to.
//! fn direct<W: World>(
//!     w: &W,
//!     pair: Qp<W>,
//!     done: verbs::Cq<W>,
//! ) -> Result<(Sq<W>, Cq<W>), Box<dyn std::error::Error>> {
//!     let (lib, verbs) = (Direct::resolve(w)?, Verbs::resolve(w)?);
//!     let (mut sq, cq) =
//!         mlx5dv::attach(&lib, &verbs, pair, done).map_err(|e| e.into_parts().0)?;
//!     // SAFETY: the pair's device was opened for this pair alone.
//!     unsafe { sq.push_requests() };
//!     Ok((sq, cq))
//! }
//!
//! /// Sends an order of 32 bytes and waits until the peer's card has it.
//! fn send<W: World>(
//!     sq: &mut Sq<W>,
//!     cq: &mut Cq<W>,
//!     order: &[u8; 32],
//! ) -> Result<(), Box<dyn std::error::Error>> {
//!     // SAFETY: the request copies its bytes and names no memory; nothing posts through verbs.
//!     unsafe { sq.post(&Wqe::send_inline(order).signalled()) }?;
//!     let done = loop {
//!         if let Some(done) = cq.poll() {
//!             break done;
//!         }
//!     };
//!     sq.retire(&done);
//!     match done.syndrome() {
//!         None => Ok(()),
//!         Some(why) => Err(format!("not sent: {why:?}").into()),
//!     }
//! }
//! ```
//!
//! A short message then takes as long on the wire as verbs' own, and its post about two thirds
//! of the time. Without [`Sq::push_requests`] the card reads each request from memory, which
//! costs a short message some 500 ns.
//!
//! What is driven: the requests of a reliable connection ([`Wqe`]) and their completions. No
//! more of mlx5dv is catalogued: a call it lacks is written in a table with its own signature.
//!
//! # Platform
//!
//! x86-64 Linux only: the types of [`abi`] are laid out as `mlx5dv.h` lays them out there, which
//! the crate's tests check against the installed header, and the fences are that processor's.
//! Building for another target is a compile error, until its layouts are checked the same way.

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!(
    "devlib-mlx5dv speaks libmlx5's ABI as x86-64 Linux lays it out: another target needs its own layouts checked first"
);

pub mod abi;
mod attach;
mod catalogue;
pub mod codes;
mod cq;
mod cq_ring;
mod cqe;
mod length;
mod library;
mod region;
mod sq;
mod sq_ring;
mod wqe;

pub use attach::{AttachError, NotAttached, attach};
pub use catalogue::{Always, Bound, Labelled, arm, mlx5dv_init_obj, mlx5dv_is_supported, post};
pub use cq::{AtCq, Cq};
pub use cq_ring::Arm;
pub use cqe::Cqe;
pub use length::{MsgLen, MsgLenError};
pub use library::{Mlx5dv, status};
pub use region::{Local, LocalError, Region, Remote};
pub use sq::{AtSq, PostError, Sq};
pub use wqe::Wqe;
