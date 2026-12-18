//! The library's C types the catalogue's signatures name, each under its C name. A test compares
//! each layout and constant here with the installed `nvml.h`, where one is installed.

#![expect(
    non_camel_case_types,
    reason = "each type keeps its C name, so the manual reads across"
)]
#![expect(
    non_snake_case,
    reason = "each field keeps its C name, so the manual reads across"
)]

use core::ffi::c_ulonglong;
use core::fmt;
use core::num::NonZeroI32;

use devlib::AsCode;

/// Writes the codes twice from one list: as constants of [`nvmlReturn_t`], which the header
/// comparison reads, and as the `NonZeroI32` constants of [`codes`](crate::codes).
macro_rules! results {
    ($($name:ident = $number:literal, $doc:literal;)*) => {
        devlib::abi! {
            /// What a function of the library answers: `SUCCESS`, or why not.
            ///
            /// A number of its own type, so that a code a newer driver answers is an ordinary
            /// value. [`name`](Self::name) gives the C name of one this crate knows.
            #[abi(c = "nvmlReturn_t", prefix = "NVML_ERROR_")]
            #[derive(thiserror::Error)]
            #[repr(transparent)]
            pub struct nvmlReturn_t(pub core::ffi::c_uint);

            impl nvmlReturn_t {
                /// The call did what it was asked.
                #[abi(c = "NVML_SUCCESS")]
                pub const SUCCESS: Self = Self(0);
                $(
                    #[doc = $doc]
                    pub const $name: Self = Self($number);
                )*
            }

            /// A device of the library's: what [`nvmlDevice_t`] points to.
            #[abi(c = "struct nvmlDevice_st", opaque)]
            pub struct nvmlDevice_st;

            /// How much of a device's BAR1 is used: the window of the card's PCI address space
            /// through which the processor, and other devices, reach the card's memory.
            #[abi(c = "nvmlBAR1Memory_t")]
            #[repr(C)]
            pub struct nvmlBAR1Memory_t {
                /// The window's size, in bytes.
                pub bar1Total: c_ulonglong,
                /// How much of it is unmapped, in bytes.
                pub bar1Free: c_ulonglong,
                /// How much of it is mapped, in bytes.
                pub bar1Used: c_ulonglong,
            }
        }

        /// The codes as a catalogue row and a test name them: each the number `nvmlReturn_t`
        /// holds for it.
        pub(crate) mod codes {
            use core::num::NonZeroI32;

            $(
                #[doc = $doc]
                pub const $name: NonZeroI32 = NonZeroI32::new($number).unwrap();
            )*

            /// Every code this crate knows with its name, in number order.
            pub const ALL: &[(&str, NonZeroI32)] = &[$((stringify!($name), $name)),*];
        }
    };
}

results! {
    UNINITIALIZED = 1, "`nvmlInit_v2` has not been called, or every start has been shut down.";
    INVALID_ARGUMENT = 2, "An argument is null or names nothing.";
    NOT_SUPPORTED = 3, "The device does not support the query.";
    NO_PERMISSION = 4, "The user may not do this.";
    ALREADY_INITIALIZED = 5, "No longer answered.";
    NOT_FOUND = 6, "Nothing was found by that name.";
    INSUFFICIENT_SIZE = 7, "A buffer given is too small.";
    INSUFFICIENT_POWER = 8, "A device's power cables are not attached properly.";
    DRIVER_NOT_LOADED = 9, "The kernel driver is not loaded.";
    TIMEOUT = 10, "The time given passed.";
    IRQ_ISSUE = 11, "The kernel found an interrupt problem with a device.";
    LIBRARY_NOT_FOUND = 12, "The library, or one it needs, was not found.";
    FUNCTION_NOT_FOUND = 13, "The installed library does not have the function.";
    CORRUPTED_INFOROM = 14, "The device's information ROM is corrupted.";
    GPU_IS_LOST = 15, "The device has fallen off the bus.";
    RESET_REQUIRED = 16, "The device must be reset before it is used again.";
    OPERATING_SYSTEM = 17, "The operating system blocks the control device.";
    LIB_RM_VERSION_MISMATCH = 18, "The library and the kernel driver are of different versions.";
    IN_USE = 19, "The device is in use.";
    MEMORY = 20, "There is not enough memory.";
    NO_DATA = 21, "There is no data.";
    VGPU_ECC_NOT_SUPPORTED = 22, "The virtual GPU operation does not work with ECC on.";
    INSUFFICIENT_RESOURCES = 23, "A resource other than memory ran out.";
    FREQ_NOT_SUPPORTED = 24, "The frequency is not supported.";
    ARGUMENT_VERSION_MISMATCH = 25, "A structure's version is not one the library takes.";
    DEPRECATED = 26, "The function is no longer supported.";
    NOT_READY = 27, "The system is not ready for the request.";
    GPU_NOT_FOUND = 28, "No device was found.";
    INVALID_STATE = 29, "The resource is not in a state that allows the operation.";
    UNKNOWN = 999, "The driver does not say what went wrong.";
}

/// A device, by the pointer the library answers for it. It means nothing once the library is
/// shut down.
pub type nvmlDevice_t = *mut nvmlDevice_st;

/// The header that declares the types of [`TYPES`].
pub const HEADERS: &[&str] = &["<nvml.h>"];

impl nvmlReturn_t {
    /// The code's name as this crate has it (`GPU_IS_LOST`), or `None` for one it does not know:
    /// a newer driver's.
    #[must_use]
    pub fn name(self) -> Option<&'static str> {
        if self == Self::SUCCESS {
            return Some("SUCCESS");
        }
        codes::ALL
            .iter()
            .find(|(_, number)| number.get().cast_unsigned() == self.0)
            .map(|(name, _)| *name)
    }

    /// `Ok` for `SUCCESS`, and the answer itself as the error for any other.
    ///
    /// # Errors
    ///
    /// Whatever the function answered that is not `SUCCESS`.
    pub fn ok(self) -> Result<(), Self> {
        if self == Self::SUCCESS {
            Ok(())
        } else {
            Err(self)
        }
    }
}

/// The C name (`NVML_ERROR_GPU_IS_LOST`), or the number where this crate has no name for it.
impl fmt::Display for nvmlReturn_t {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            Some("SUCCESS") => f.write_str("NVML_SUCCESS"),
            Some(name) => write!(f, "NVML_ERROR_{name}"),
            None => write!(f, "nvmlReturn_t({})", self.0),
        }
    }
}

impl AsCode for nvmlReturn_t {
    #[inline(always)]
    fn as_code(&self) -> i32 {
        self.0.cast_signed()
    }

    #[inline(always)]
    fn from_code(code: NonZeroI32) -> Self {
        Self(code.get().cast_unsigned())
    }
}

#[cfg(test)]
mod tests {
    use devlib::AsCode;

    use super::{codes, nvmlReturn_t};

    #[test]
    fn a_code_prints_as_its_c_name_and_an_unknown_one_as_its_number() {
        assert_eq!(nvmlReturn_t::SUCCESS.to_string(), "NVML_SUCCESS");
        assert_eq!(
            nvmlReturn_t::GPU_IS_LOST.to_string(),
            "NVML_ERROR_GPU_IS_LOST"
        );
        assert_eq!(nvmlReturn_t(400).to_string(), "nvmlReturn_t(400)");
        assert_eq!(nvmlReturn_t::SUCCESS.ok(), Ok(()));
        for (name, number) in codes::ALL {
            let answer = nvmlReturn_t::from_code(*number);
            assert_eq!(
                (answer.name(), answer.as_code()),
                (Some(*name), number.get())
            );
            assert_eq!(answer.ok(), Err(answer));
        }
    }
}
