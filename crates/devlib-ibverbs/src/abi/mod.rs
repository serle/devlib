//! libibverbs' C types, as `infiniband/verbs.h` declares them: the ones the catalogue's
//! signatures name.
//!
//! A type the program only passes on is opaque here, though the header gives it fields: only a
//! pointer to one is ever held.
//!
//! A C enum is an integer newtype with its constants; a C function still takes and answers
//! the plain integer (`attr_mask: c_int`), so a constant is passed as its `.0` or `.bits()`.

#![expect(
    non_camel_case_types,
    reason = "each type keeps its C name, so the header and the man pages read across"
)]

mod attr;
mod context;
mod device_ex;
mod objects;
mod types;
mod work;

pub use attr::*;
pub use context::*;
pub use device_ex::*;
pub use objects::*;
pub use types::*;
pub use work::*;

/// Every type of this module as C names it, with the layout Rust gives it, in a group per file: what
/// a probe compiled against the installed header is compared with.
pub const TYPES: [&[devlib::abi::Type]; 6] = [
    types::TYPES,
    attr::TYPES,
    context::TYPES,
    device_ex::TYPES,
    objects::TYPES,
    work::TYPES,
];

/// Every function type here, a callback, with what it takes and answers, one list per group:
/// what the crate's `prototypes` test compares with the headers' own types.
pub const CALLBACKS: [&[devlib::abi::Callback]; 6] = [
    types::CALLBACKS,
    attr::CALLBACKS,
    context::CALLBACKS,
    device_ex::CALLBACKS,
    objects::CALLBACKS,
    work::CALLBACKS,
];

/// The header that declares the types of [`TYPES`].
pub const HEADERS: &[&str] = &["<infiniband/verbs.h>"];
