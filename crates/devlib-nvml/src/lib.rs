//! NVIDIA's management library, NVML, for devlib, as far as one question goes: how much of a
//! GPU's BAR1 is there, and how much of it is free. CUDA does not answer it.
//!
//! BAR1 is the window of the card's PCI address space through which the processor, and other
//! devices, reach the card's memory. A network card that writes straight into GPU memory needs
//! that memory mapped there, so the free part bounds how much more can be shared.
//!
//! ```no_run
//! use devlib_nvml::{Bar1, Session};
//! use worldports::World;
//!
//! /// The calls it takes.
//! #[devlib::table(library = devlib_nvml::Nvml)]
//! struct Lib {
//!     nvmlInit_v2: _,
//!     nvmlShutdown: _,
//!     nvmlDeviceGetHandleByUUID: _,
//!     nvmlDeviceGetBAR1MemoryInfo: _,
//! }
//!
//! /// BAR1 of the device of that UUID, as `devlib_cuda::Context::uuid` gives it.
//! fn bar1<W: World>(w: &W, uuid: [u8; 16]) -> Result<Bar1, Box<dyn std::error::Error>> {
//!     let lib = Lib::resolve(w)?;
//!     let session = Session::start(&lib)?;
//!     Ok(session.device(&lib, uuid)?.bar1(&lib)?)
//! }
//! ```
//!
//! No more of NVML is catalogued: a call it lacks is written in a table with its own signature.
//!
//! # Platform
//!
//! x86-64 Linux only: the types of [`abi`] are laid out as `nvml.h` lays them out there, which
//! the crate's tests check against the installed header. Building for another target is a
//! compile error, until its layouts are checked the same way.

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!(
    "devlib-nvml speaks NVML's ABI as x86-64 Linux lays it out: another target needs its own layouts checked first"
);

pub mod abi;
mod catalogue;
pub mod codes;
mod error;
mod library;
mod session;

pub use catalogue::{
    Always, Bound, Labelled, nvmlDeviceGetBAR1MemoryInfo, nvmlDeviceGetHandleByUUID, nvmlInit_v2,
    nvmlShutdown,
};
pub use error::{CallError, DestroyError, NotEnded};
pub use library::{Nvml, NvmlVersion, status};
pub use session::{Bar1, Device, Session};
