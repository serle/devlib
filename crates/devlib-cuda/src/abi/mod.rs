//! The library's C types, as its manual declares them: the ones the catalogue's signatures
//! name, always written qualified (`abi::CUstream`).
//!
//! Every type keeps its C name. A test compares each layout and constant here with the
//! installed `cuda.h`, where one is installed.

#![expect(
    non_camel_case_types,
    reason = "each type keeps its C name, so the manual reads across"
)]
#![expect(
    non_snake_case,
    reason = "each field keeps its C name, so the manual reads across"
)]

mod enums;
mod handles;
mod result;
mod structs;

pub use enums::*;
pub use handles::*;
pub use result::CUresult;
pub(crate) use result::codes;
pub use structs::*;

/// Every type of this module as C names it, with the layout Rust gives it, in four groups: the
/// answer, the handles, the enumerations and the structures.
pub const TYPES: [&[devlib::abi::Type]; 4] =
    [result::TYPES, handles::TYPES, enums::TYPES, structs::TYPES];

/// Every function type here, a callback, with what it takes and answers, one list per group:
/// what the crate's `prototypes` test compares with the headers' own types.
pub const CALLBACKS: [&[devlib::abi::Callback]; 4] = [
    result::CALLBACKS,
    handles::CALLBACKS,
    enums::CALLBACKS,
    structs::CALLBACKS,
];

/// The header that declares the types of [`TYPES`].
pub const HEADERS: &[&str] = &["<cuda.h>"];
