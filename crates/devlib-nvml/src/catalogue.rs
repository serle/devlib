//! The library's entries, as far as BAR1's size goes: a start and its shutdown, a device by its
//! UUID, and the query.

#![expect(
    non_snake_case,
    reason = "each method and argument keeps its C name, so the manual reads across"
)]

use core::ffi::c_char;

use crate::abi;
use crate::library::Nvml;

devlib::catalogue! {
    // SAFETY: every signature is the one `nvml.h` gives, which the `prototypes` test compares with
    // the installed header, and each type is laid out as `crate::abi` has it.
    unsafe library: Nvml,
    file: "libnvidia-ml.so.1",
    codes: crate::codes,
    functions: {
        /// Starts the library for the process. Starts are counted: each is undone by one
        /// `nvmlShutdown`.
        nvmlInit_v2: {
            signature: unsafe extern "C" fn() -> abi::nvmlReturn_t,
            fails: { code: returned }, environmental: [DRIVER_NOT_LOADED, NO_PERMISSION],
            on: none, moves_ownership: true, refused_writes: nothing,
        },
        /// Undoes one start. The last one stops the library, and every device it answered then
        /// means nothing.
        nvmlShutdown: {
            signature: unsafe extern "C" fn() -> abi::nvmlReturn_t,
            fails: { code: returned }, misuse: [UNINITIALIZED],
            on: none, moves_ownership: true, undoes: true,
        },
        /// The device of the UUID `uuid`, written as `nvidia-smi` prints it (`GPU-` and 8-4-4-4-12
        /// hex digits).
        nvmlDeviceGetHandleByUUID: {
            signature: unsafe extern "C" fn(
                uuid: *const c_char, device: *mut abi::nvmlDevice_t,
            ) -> abi::nvmlReturn_t,
            fails: { code: returned }, environmental: [NOT_FOUND, GPU_IS_LOST],
            misuse: [UNINITIALIZED, INVALID_ARGUMENT], on: none, moves_ownership: false,
            refused_writes: nothing,
        },
        /// How much of the device's BAR1 there is, is free and is used, in bytes.
        nvmlDeviceGetBAR1MemoryInfo: {
            signature: unsafe extern "C" fn(
                device: abi::nvmlDevice_t, bar1Memory: *mut abi::nvmlBAR1Memory_t,
            ) -> abi::nvmlReturn_t,
            fails: { code: returned }, environmental: [NOT_SUPPORTED, GPU_IS_LOST],
            misuse: [UNINITIALIZED, INVALID_ARGUMENT], on: device, moves_ownership: false,
            refused_writes: nothing,
        },
    },
}
