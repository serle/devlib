//! The fixture getters' entries as a catalogue: one asked of the library's getter at a version,
//! and one asked of the device getter, for a device.

use core::ffi::{c_int, c_void};

pub use super::FxGetter;

crate::catalogue! {
    // SAFETY: the signatures are those of `tests/fixtures/c/fxgpa.c`.
    unsafe library: FxGetter,
    file: "libfxgpa.so.1",
    functions: {
        /// The form of 100: answers 1.
        fxgpa_ctx: {
            signature: unsafe extern "C" fn() -> c_int,
            fails: never, on: none, moves_ownership: false, since: 100,
        },
    },
    slots: [{
        handle: *mut c_void,
        getter: fxgpa_device_get,
        entries: {
            /// The device's own entry: answers 42.
            fxgpa_dev: {
                signature: unsafe extern "C" fn() -> c_int,
                fails: never, on: none, moves_ownership: false,
            },
            /// One the device getter has no answer for.
            fxgpa_dev_nope: {
                signature: unsafe extern "C" fn() -> c_int,
                fails: never, on: none, moves_ownership: false,
            },
        },
    }],
}
