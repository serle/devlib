// Copyright 2015-2026 The Khronos Group Inc.
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! `VkResult`, the answer of every function that can fail, and its codes: once as constants of
//! the type, and once as the numbers a catalogue row and a test name them by. Transcribed from
//! `vk.xml` 1.4.341: every code of the core and of every extension that is not a platform's or
//! provisional.

use core::fmt;
use core::num::NonZeroI32;

use devlib::AsCode;

/// Writes the codes twice from one list: as constants of [`VkResult`], which the header
/// comparison reads, and as the `NonZeroI32` constants of [`codes`](crate::codes).
macro_rules! results {
    ($($name:ident = $number:literal, $doc:literal;)*) => {
        devlib::abi! {
            /// What a function of the library answers: `SUCCESS`; a positive code, which is
            /// news and no failure (`NOT_READY`, `TIMEOUT`, `INCOMPLETE`); or a negative one,
            /// which is the failure.
            ///
            /// A number of its own type, so that a code a newer driver answers is an ordinary
            /// value. [`name`](Self::name) gives the name of one this crate knows.
            #[abi(c = "VkResult", prefix = "VK_")]
            #[derive(thiserror::Error)]
            #[repr(transparent)]
            pub struct VkResult(pub core::ffi::c_int);

            impl VkResult {
                /// The call did what it was asked.
                pub const SUCCESS: Self = Self(0);
                $(
                    #[doc = $doc]
                    pub const $name: Self = Self($number);
                )*
            }
        }

        /// The codes as a catalogue row and a test name them: each the number `VkResult`
        /// holds for it.
        pub mod codes {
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
    ERROR_NOT_ENOUGH_SPACE_KHR = -1000483000, "The application-provided space is too small.";
    ERROR_COMPRESSION_EXHAUSTED_EXT = -1000338000, "The image could not be compressed in the space asked.";
    ERROR_INVALID_VIDEO_STD_PARAMETERS_KHR = -1000299000, "The video standard parameters are invalid.";
    ERROR_INVALID_OPAQUE_CAPTURE_ADDRESS = -1000257000, "An opaque capture address is not one the device can give.";
    ERROR_PRESENT_TIMING_QUEUE_FULL_EXT = -1000208000, "The present timing queue is full.";
    ERROR_NOT_PERMITTED = -1000174001, "The call is not permitted, at the priority or in the mode asked.";
    ERROR_FRAGMENTATION = -1000161000, "A pool is too fragmented to allocate from.";
    ERROR_INVALID_DRM_FORMAT_MODIFIER_PLANE_LAYOUT_EXT = -1000158000, "A plane layout does not suit the format modifier.";
    ERROR_INVALID_EXTERNAL_HANDLE = -1000072003, "An external handle is not one the call can use.";
    ERROR_OUT_OF_POOL_MEMORY = -1000069000, "A pool has no memory left.";
    ERROR_VIDEO_STD_VERSION_NOT_SUPPORTED_KHR = -1000023005, "The video standard version is not supported.";
    ERROR_VIDEO_PROFILE_CODEC_NOT_SUPPORTED_KHR = -1000023004, "The video codec is not supported.";
    ERROR_VIDEO_PROFILE_FORMAT_NOT_SUPPORTED_KHR = -1000023003, "The video profile format is not supported.";
    ERROR_VIDEO_PROFILE_OPERATION_NOT_SUPPORTED_KHR = -1000023002, "The video profile operation is not supported.";
    ERROR_VIDEO_PICTURE_LAYOUT_NOT_SUPPORTED_KHR = -1000023001, "The video picture layout is not supported.";
    ERROR_IMAGE_USAGE_NOT_SUPPORTED_KHR = -1000023000, "The image usage is not supported for video.";
    ERROR_INVALID_SHADER_NV = -1000012000, "A shader did not compile.";
    ERROR_VALIDATION_FAILED = -1000011001, "A validation layer found a mistake in the call.";
    ERROR_INCOMPATIBLE_DISPLAY_KHR = -1000003001, "The display does not suit the swapchain.";
    ERROR_OUT_OF_DATE_KHR = -1000001004, "A swapchain no longer matches its surface.";
    ERROR_NATIVE_WINDOW_IN_USE_KHR = -1000000001, "The window is already in use.";
    ERROR_SURFACE_LOST_KHR = -1000000000, "A surface is no longer available.";
    ERROR_UNKNOWN = -13, "The driver does not say what went wrong.";
    ERROR_FRAGMENTED_POOL = -12, "A pool is too fragmented to allocate from.";
    ERROR_FORMAT_NOT_SUPPORTED = -11, "The format is not supported for the use asked.";
    ERROR_TOO_MANY_OBJECTS = -10, "Too many objects of the kind exist already.";
    ERROR_INCOMPATIBLE_DRIVER = -9, "No driver offers the API version asked for.";
    ERROR_FEATURE_NOT_PRESENT = -8, "A feature asked for is not offered.";
    ERROR_EXTENSION_NOT_PRESENT = -7, "An extension asked for is not offered.";
    ERROR_LAYER_NOT_PRESENT = -6, "A layer asked for is not installed.";
    ERROR_MEMORY_MAP_FAILED = -5, "The memory could not be mapped.";
    ERROR_DEVICE_LOST = -4, "The device is lost: every later wait, idle and submit of it answers this.";
    ERROR_INITIALIZATION_FAILED = -3, "Something the call needs could not be initialised.";
    ERROR_OUT_OF_DEVICE_MEMORY = -2, "The device has no memory left for the call.";
    ERROR_OUT_OF_HOST_MEMORY = -1, "The host has no memory left for the call.";
    NOT_READY = 1, "Not finished yet: an answer, not a failure.";
    TIMEOUT = 2, "A wait reached its time limit: an answer, not a failure.";
    EVENT_SET = 3, "The event is set: an answer.";
    EVENT_RESET = 4, "The event is unset: an answer.";
    INCOMPLETE = 5, "The array given was too small for every answer: an answer, with as many as fit written.";
    SUBOPTIMAL_KHR = 1000001003, "A swapchain still works, but no longer matches its surface: an answer.";
    THREAD_IDLE_KHR = 1000268000, "A deferred operation has no work for this thread now: an answer.";
    THREAD_DONE_KHR = 1000268001, "A deferred operation needs no more threads: an answer.";
    OPERATION_DEFERRED_KHR = 1000268002, "The operation was deferred: an answer.";
    OPERATION_NOT_DEFERRED_KHR = 1000268003, "The operation was done at once, not deferred: an answer.";
    PIPELINE_COMPILE_REQUIRED = 1000297000, "A pipeline would need compiling, which the call was told not to do: an answer.";
    INCOMPATIBLE_SHADER_BINARY_EXT = 1000482000, "A shader binary does not suit this device: an answer.";
    PIPELINE_BINARY_MISSING_KHR = 1000483000, "A pipeline binary was not in the cache: an answer.";
}

impl VkResult {
    /// The code's name as this crate has it (`ERROR_OUT_OF_DEVICE_MEMORY`), or `None` for one
    /// it does not know: a newer driver's.
    #[must_use]
    pub fn name(self) -> Option<&'static str> {
        if self == Self::SUCCESS {
            return Some("SUCCESS");
        }
        codes::ALL
            .iter()
            .find(|(_, number)| number.get() == self.0)
            .map(|(name, _)| *name)
    }

    /// Whether the answer is a failure: negative.
    #[must_use]
    pub const fn failed(self) -> bool {
        self.0 < 0
    }
}

/// The C name (`VK_ERROR_DEVICE_LOST`), or the number where this crate has no name for it.
impl fmt::Display for VkResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            Some(name) => write!(f, "VK_{name}"),
            None => write!(f, "VkResult({})", self.0),
        }
    }
}

impl AsCode for VkResult {
    #[inline(always)]
    fn as_code(&self) -> i32 {
        self.0
    }

    #[inline(always)]
    fn from_code(code: NonZeroI32) -> Self {
        Self(code.get())
    }
}

#[cfg(test)]
mod tests {
    use core::num::NonZeroI32;

    use devlib::AsCode;

    use super::{VkResult, codes};

    #[test]
    fn a_code_prints_as_its_c_name_and_an_unknown_one_as_its_number() {
        assert_eq!(VkResult::SUCCESS.to_string(), "VK_SUCCESS");
        assert_eq!(
            VkResult::ERROR_DEVICE_LOST.to_string(),
            "VK_ERROR_DEVICE_LOST"
        );
        assert_eq!(VkResult(-31_337).to_string(), "VkResult(-31337)");
        assert!(VkResult::ERROR_OUT_OF_HOST_MEMORY.failed());
        assert!(!VkResult::TIMEOUT.failed());
    }

    #[test]
    fn the_codes_a_row_names_are_the_numbers_the_answer_holds() {
        assert_eq!(codes::ERROR_OUT_OF_DEVICE_MEMORY.get(), -2);
        assert_eq!(VkResult::from_code(codes::INCOMPLETE), VkResult::INCOMPLETE);
        assert_eq!(
            VkResult::ERROR_INVALID_EXTERNAL_HANDLE.as_code(),
            -1_000_072_003
        );
        assert_eq!(codes::ALL.len(), 48);
        let numbers: Vec<NonZeroI32> = codes::ALL.iter().map(|code| code.1).collect();
        assert!(numbers.is_sorted(), "in number order");
        for (name, number) in codes::ALL {
            assert_eq!(VkResult::from_code(*number).name(), Some(*name));
        }
    }
}
