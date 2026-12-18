//! `CUresult`, the answer of every function of the library, and its codes: once as constants
//! of the type, and once as the numbers a catalogue row and a test name them by.

use core::fmt;
use core::num::NonZeroI32;

use devlib::AsCode;

/// Writes the codes twice from one list: as constants of [`CUresult`], which the header
/// comparison reads, and as the `NonZeroI32` constants of [`codes`](crate::codes).
macro_rules! results {
    ($($name:ident = $number:literal, $doc:literal;)*) => {
        devlib::abi! {
            /// What a function of the library answers: `SUCCESS`, or why not.
            ///
            /// A number of its own type, so that a code a newer driver answers is an ordinary
            /// value. [`name`](Self::name) gives the C name of one this crate knows.
            #[abi(c = "CUresult", prefix = "CUDA_ERROR_")]
            #[derive(thiserror::Error)]
            #[repr(transparent)]
            pub struct CUresult(pub core::ffi::c_uint);

            impl CUresult {
                /// The call did what it was asked.
                #[abi(c = "CUDA_SUCCESS")]
                pub const SUCCESS: Self = Self(0);
                $(
                    #[doc = $doc]
                    pub const $name: Self = Self($number);
                )*
            }
        }

        /// The codes as a catalogue row and a test name them: each the number `CUresult`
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
    INVALID_VALUE = 1, "An argument is out of range or null.";
    OUT_OF_MEMORY = 2, "The device or the host has no memory left for the request.";
    NOT_INITIALIZED = 3, "`cuInit` has not been called, or the process is a forked child.";
    DEINITIALIZED = 4, "The driver is shutting down.";
    PROFILER_DISABLED = 5, "Profiling is not enabled for this run.";
    PROFILER_NOT_INITIALIZED = 6, "No longer answered.";
    PROFILER_ALREADY_STARTED = 7, "No longer answered.";
    PROFILER_ALREADY_STOPPED = 8, "No longer answered.";
    STUB_LIBRARY = 34, "The library loaded is the build-time stub, not the driver's.";
    DEVICE_UNAVAILABLE = 46, "The device is in exclusive or prohibited mode and taken.";
    NO_DEVICE = 100, "The driver finds no device it can use.";
    INVALID_DEVICE = 101, "The device number names no device.";
    DEVICE_NOT_LICENSED = 102, "The device has no licence for compute.";
    INVALID_IMAGE = 200, "The module's image is not one the driver can load.";
    INVALID_CONTEXT = 201, "No context is current on the thread, or the context is destroyed.";
    CONTEXT_ALREADY_CURRENT = 202, "No longer answered: the context is already current.";
    MAP_FAILED = 205, "A mapping could not be made.";
    UNMAP_FAILED = 206, "A mapping could not be undone.";
    ARRAY_IS_MAPPED = 207, "The array is mapped, so it cannot be destroyed.";
    ALREADY_MAPPED = 208, "The resource is already mapped.";
    NO_BINARY_FOR_GPU = 209, "The module holds no code for this device.";
    ALREADY_ACQUIRED = 210, "The resource is already acquired.";
    NOT_MAPPED = 211, "The resource is not mapped.";
    NOT_MAPPED_AS_ARRAY = 212, "The resource is mapped, but not as an array.";
    NOT_MAPPED_AS_POINTER = 213, "The resource is mapped, but not as a pointer.";
    ECC_UNCORRECTABLE = 214, "The device met a memory error it could not correct.";
    UNSUPPORTED_LIMIT = 215, "The device does not support the limit asked for.";
    CONTEXT_ALREADY_IN_USE = 216, "The context is bound to another thread.";
    PEER_ACCESS_UNSUPPORTED = 217, "The two devices cannot read each other's memory.";
    INVALID_PTX = 218, "The module's PTX did not compile.";
    INVALID_GRAPHICS_CONTEXT = 219, "The graphics context is not one the driver can use.";
    NVLINK_UNCORRECTABLE = 220, "A link between devices met an error it could not correct.";
    JIT_COMPILER_NOT_FOUND = 221, "The driver's PTX compiler library was not found.";
    UNSUPPORTED_PTX_VERSION = 222, "The PTX is newer than the driver's compiler.";
    JIT_COMPILATION_DISABLED = 223, "Compiling PTX is turned off.";
    UNSUPPORTED_EXEC_AFFINITY = 224, "The device does not support the execution affinity asked for.";
    UNSUPPORTED_DEVSIDE_SYNC = 225, "The kernel synchronises on the device, which the device does not support.";
    INVALID_SOURCE = 300, "The device kernel's source is invalid.";
    FILE_NOT_FOUND = 301, "The file was not found.";
    SHARED_OBJECT_SYMBOL_NOT_FOUND = 302, "A symbol of a shared object did not resolve.";
    SHARED_OBJECT_INIT_FAILED = 303, "A shared object failed to initialise.";
    OPERATING_SYSTEM = 304, "A call of the operating system failed.";
    INVALID_HANDLE = 400, "A handle is not one the library gave out, or is of the wrong kind.";
    ILLEGAL_STATE = 401, "What the call needs is not in the state the call needs it in.";
    LOSSY_QUERY = 402, "The answer would lose information.";
    NOT_FOUND = 500, "A name was not found: a kernel, a global, a function of the library.";
    NOT_READY = 600, "The work asked about is not finished yet: an answer, not a failure.";
    ILLEGAL_ADDRESS = 700, "A kernel read or wrote memory it may not. The process's use of the device is over.";
    LAUNCH_OUT_OF_RESOURCES = 701, "The launch needs more registers, threads or shared memory than the device has.";
    LAUNCH_TIMEOUT = 702, "A kernel ran longer than the device allows.";
    LAUNCH_INCOMPATIBLE_TEXTURING = 703, "A kernel uses a texturing mode the device does not support.";
    PEER_ACCESS_ALREADY_ENABLED = 704, "Peer access to that context is already enabled.";
    PEER_ACCESS_NOT_ENABLED = 705, "Peer access to that context was never enabled.";
    PRIMARY_CONTEXT_ACTIVE = 708, "The device's primary context is already active.";
    CONTEXT_IS_DESTROYED = 709, "The current context has been destroyed.";
    ASSERT = 710, "A kernel's assertion failed. The process's use of the device is over.";
    TOO_MANY_PEERS = 711, "The devices cannot hold another peer mapping.";
    HOST_MEMORY_ALREADY_REGISTERED = 712, "The host memory is already registered.";
    HOST_MEMORY_NOT_REGISTERED = 713, "The host memory is not registered.";
    HARDWARE_STACK_ERROR = 714, "A kernel overflowed its stack. The process's use of the device is over.";
    ILLEGAL_INSTRUCTION = 715, "A kernel ran an instruction the device does not have.";
    MISALIGNED_ADDRESS = 716, "A kernel read or wrote at an address not aligned for the access.";
    INVALID_ADDRESS_SPACE = 717, "A kernel used an address in a space the instruction does not take.";
    INVALID_PC = 718, "A kernel's program counter left its code.";
    LAUNCH_FAILED = 719, "A kernel failed in a way the device does not name. The process's use of the device is over.";
    COOPERATIVE_LAUNCH_TOO_LARGE = 720, "A cooperative launch asks for more blocks than can run at once.";
    NOT_PERMITTED = 800, "The call is not allowed here.";
    NOT_SUPPORTED = 801, "The device or the system does not support the call.";
    SYSTEM_NOT_READY = 802, "The system is not ready to start a context.";
    SYSTEM_DRIVER_MISMATCH = 803, "The library and the kernel driver are of different versions.";
    COMPAT_NOT_SUPPORTED_ON_DEVICE = 804, "Forward compatibility is not supported on the device.";
    MPS_CONNECTION_FAILED = 805, "The multi-process service's control daemon was not reached.";
    MPS_RPC_FAILURE = 806, "A call to the multi-process service failed.";
    MPS_SERVER_NOT_READY = 807, "The multi-process service is not ready.";
    MPS_MAX_CLIENTS_REACHED = 808, "The multi-process service has no room for another client.";
    MPS_MAX_CONNECTIONS_REACHED = 809, "The multi-process service has no room for another connection.";
    MPS_CLIENT_TERMINATED = 810, "The multi-process service ended this client.";
    CDP_NOT_SUPPORTED = 811, "The program launches kernels from kernels, which the configuration does not support.";
    CDP_VERSION_MISMATCH = 812, "The program launches kernels from kernels in a version the driver does not support.";
    STREAM_CAPTURE_UNSUPPORTED = 900, "The call cannot be captured into a graph, and the stream is being captured.";
    STREAM_CAPTURE_INVALIDATED = 901, "An earlier mistake spoilt the capture.";
    STREAM_CAPTURE_MERGE = 902, "Two captures that began apart would be merged.";
    STREAM_CAPTURE_UNMATCHED = 903, "The capture was not begun on this stream.";
    STREAM_CAPTURE_UNJOINED = 904, "The capture forked and did not join.";
    STREAM_CAPTURE_ISOLATION = 905, "A dependency would cross the capture's edge.";
    STREAM_CAPTURE_IMPLICIT = 906, "The call would depend on the stream that is current by default.";
    CAPTURED_EVENT = 907, "The event was last recorded in a stream being captured.";
    STREAM_CAPTURE_WRONG_THREAD = 908, "The capture was begun by another thread, in the mode that binds it to one.";
    TIMEOUT = 909, "A wait reached its time limit.";
    GRAPH_EXEC_UPDATE_FAILURE = 910, "The graph differs from the one the executable graph was made from in a way an update cannot follow.";
    EXTERNAL_DEVICE = 911, "A device outside the driver failed.";
    INVALID_CLUSTER_SIZE = 912, "The launch's cluster does not fit the device.";
    FUNCTION_NOT_LOADED = 913, "The function's code is not loaded.";
    INVALID_RESOURCE_TYPE = 914, "The resource is not of the kind the call takes.";
    INVALID_RESOURCE_CONFIGURATION = 915, "The resources do not make a share the device can give.";
    UNKNOWN = 999, "The driver does not say what went wrong.";
}

impl CUresult {
    /// The code's name as this crate has it (`OUT_OF_MEMORY`), or `None` for one it does not
    /// know: a newer driver's.
    #[must_use]
    pub fn name(self) -> Option<&'static str> {
        if self == Self::SUCCESS {
            return Some("SUCCESS");
        }
        let known = codes::ALL.iter();
        known
            .into_iter()
            .find(|(_, number)| number.get().cast_unsigned() == self.0)
            .map(|(name, _)| *name)
    }

    /// `Ok` for `SUCCESS`, and the answer itself as the error for any other.
    ///
    /// # Errors
    ///
    /// Whatever the function answered that is not `SUCCESS`: `NOT_READY` too, which a caller
    /// of a query looks at before it calls this.
    pub fn ok(self) -> Result<(), Self> {
        if self == Self::SUCCESS {
            Ok(())
        } else {
            Err(self)
        }
    }
}

/// The C name (`CUDA_ERROR_OUT_OF_MEMORY`), or the number where this crate has no name for it.
impl fmt::Display for CUresult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            Some("SUCCESS") => f.write_str("CUDA_SUCCESS"),
            Some(name) => write!(f, "CUDA_ERROR_{name}"),
            None => write!(f, "CUresult({})", self.0),
        }
    }
}

impl AsCode for CUresult {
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
    use core::num::NonZeroI32;

    use devlib::AsCode;

    use super::{CUresult, codes};

    #[test]
    fn a_code_prints_as_its_c_name_and_an_unknown_one_as_its_number() {
        assert_eq!(CUresult::SUCCESS.to_string(), "CUDA_SUCCESS");
        assert_eq!(
            CUresult::OUT_OF_MEMORY.to_string(),
            "CUDA_ERROR_OUT_OF_MEMORY"
        );
        assert_eq!(CUresult(31_337).to_string(), "CUresult(31337)");
        assert_eq!(CUresult(31_337).name(), None);
        assert_eq!(CUresult::NOT_READY.ok(), Err(CUresult::NOT_READY));
        assert_eq!(CUresult::SUCCESS.ok(), Ok(()));
    }

    #[test]
    fn the_codes_a_row_names_are_the_numbers_the_answer_holds() {
        assert_eq!(codes::OUT_OF_MEMORY.get(), 2);
        assert_eq!(CUresult::from_code(codes::NOT_READY), CUresult::NOT_READY);
        assert_eq!(CUresult::ILLEGAL_ADDRESS.as_code(), 700);
        assert_eq!(codes::ALL.len(), 96);
        let numbers: Vec<NonZeroI32> = codes::ALL.iter().map(|code| code.1).collect();
        assert!(numbers.is_sorted(), "in number order");
        for (name, number) in codes::ALL {
            let answer = CUresult::from_code(*number);
            assert_eq!(answer.name(), Some(*name));
        }
    }
}
