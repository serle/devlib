// Copyright 2015-2026 The Khronos Group Inc.
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The library's C types, as the Vulkan registry (`vk.xml` 1.4.341) declares them: the ones
//! the catalogue's signatures and the owners name, always written qualified
//! (`abi::VkDevice`).
//!
//! Every type keeps its C name. A test compares each layout and constant here with the
//! installed `vulkan_core.h`. Every structure that begins with `sType` has `new()`, which
//! writes it, every other field zero.

#![expect(
    non_snake_case,
    reason = "each field keeps its C name, so the specification reads across"
)]

mod command;
mod format;
mod handles;
mod image;
mod instance;
mod memory;
mod physical;
mod result;
mod sync;

pub use command::*;
pub use format::*;
pub use handles::*;
pub use image::*;
pub use instance::*;
pub use memory::*;
pub use physical::*;
pub use result::VkResult;
pub(crate) use result::codes;
pub use sync::*;

/// Every type of this module as C names it, with the layout Rust gives it, in nine groups.
///
/// They are the answer, the handles and constants, the instance, the physical device, formats,
/// memory, images, synchronisation and commands.
pub const TYPES: [&[devlib::abi::Type]; 9] = [
    result::TYPES,
    handles::TYPES,
    instance::TYPES,
    physical::TYPES,
    format::TYPES,
    memory::TYPES,
    image::TYPES,
    sync::TYPES,
    command::TYPES,
];

/// No function type: devlib calls no Vulkan function with a callback, and the allocator is
/// opaque.
pub const CALLBACKS: [&[devlib::abi::Callback]; 0] = [];

/// The header that declares the types of [`TYPES`].
pub const HEADERS: &[&str] = &["<vulkan/vulkan_core.h>"];
