//! libmlx5's C types, as `infiniband/mlx5dv.h` declares them: what `mlx5dv_init_obj` answers,
//! and the words the card reads and writes in a queue.
//!
//! A field the header declares `__be16`, `__be32` or `__be64` holds its value in network byte
//! order: it is written with `to_be` and read with `from_be`.

#![expect(
    non_camel_case_types,
    reason = "each type keeps its C name, so the header and the card's manual read across"
)]

mod codes;
mod objects;
mod queue;

pub use codes::*;
pub use objects::*;
pub use queue::*;

/// Every type of this module as C names it, with the layout Rust gives it, in a group per file:
/// what a probe compiled against the installed header is compared with.
pub const TYPES: [&[devlib::abi::Type]; 3] = [codes::TYPES, objects::TYPES, queue::TYPES];

/// Every function pointer type of this module: the header has none here.
pub const CALLBACKS: [&[devlib::abi::Callback]; 3] =
    [codes::CALLBACKS, objects::CALLBACKS, queue::CALLBACKS];

/// The header that declares the types of [`TYPES`].
pub const HEADERS: &[&str] = &["<infiniband/mlx5dv.h>"];
