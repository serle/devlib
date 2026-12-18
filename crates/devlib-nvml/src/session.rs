//! The library started, owned and counted: [`Session`], a [`Device`] of it, and the device's
//! [`Bar1`].

use core::fmt::{self, Write};
use core::ptr;

use devlib::{Binds, Counted, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi::{self, nvmlReturn_t};
use crate::catalogue::{
    Bound, nvmlDeviceGetBAR1MemoryInfo, nvmlDeviceGetHandleByUUID, nvmlInit_v2, nvmlShutdown,
};
use crate::error::{CallError, DestroyError, check};

/// The start a [`Session`] counts.
struct Started<W: World> {
    shutdown: Bound<W, One<nvmlShutdown>>,
}

impl<W: World> Undo for Started<W> {
    const WHAT: &str = "NVML session";
    type World = W;
    fn world(&self) -> &W {
        self.shutdown.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the start was this value's, and its last count is going: no device of it is
        // left, since each holds a count.
        let code = unsafe { self.shutdown.always().nvmlShutdown() };
        Undone::by_code(code.0)
    }
}

/// The library, started: shut down when its last count is dropped.
///
/// The library counts its starts, so another user of it in the process is not disturbed.
/// `Clone` adds a count, and every [`Device`] holds one. A drop in a forked child calls nothing.
pub struct Session<W: World> {
    counted: Counted<Started<W>>,
}

impl<W: World> Session<W> {
    /// Starts the library.
    ///
    /// # Errors
    ///
    /// `nvmlInit_v2`'s refusal: `DRIVER_NOT_LOADED`, or `NO_PERMISSION`.
    #[track_caller]
    pub fn start<T>(lib: &Bound<W, T>) -> Result<Self, CallError>
    where
        T: Binds<nvmlInit_v2> + Binds<nvmlShutdown>,
    {
        // SAFETY: it takes no argument; the start is undone once, by the count's end.
        check(nvmlInit_v2::ENTRY, unsafe { lib.nvmlInit_v2() })?;
        Ok(Self {
            counted: Counted::new(Started {
                shutdown: lib.only::<nvmlShutdown>(),
            }),
        })
    }

    /// The device of that UUID: the 16 bytes `cuDeviceGetUuid` and Vulkan's `deviceUUID` answer.
    ///
    /// # Errors
    ///
    /// `NOT_FOUND` where no device has it; `UNINITIALIZED` in a forked child, where no call is
    /// made; otherwise the library's refusal.
    pub fn device<T>(&self, lib: &Bound<W, T>, uuid: [u8; 16]) -> Result<Device<W>, CallError>
    where
        T: Binds<nvmlDeviceGetHandleByUUID>,
    {
        self.here(lib.world(), nvmlDeviceGetHandleByUUID::ENTRY)?;
        let name = Name::of(uuid);
        let mut raw: abi::nvmlDevice_t = ptr::null_mut();
        // SAFETY: the name is NUL-terminated and `raw` is valid for the write.
        let answer =
            unsafe { lib.nvmlDeviceGetHandleByUUID(name.bytes.as_ptr().cast(), &raw mut raw) };
        check(nvmlDeviceGetHandleByUUID::ENTRY, answer)?;
        Ok(Device {
            raw,
            session: self.clone(),
        })
    }

    /// Undoes the start now.
    ///
    /// # Errors
    ///
    /// [`DestroyError`] with the session back: `Shared` while a device or a clone holds a count;
    /// `Forked` in a process that did not start it; or the library's refusal.
    pub fn shutdown(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|started| {
                // SAFETY: as the undo's: this is the last count, in the starting process.
                let answer = unsafe { started.shutdown.nvmlShutdown() };
                check(nvmlShutdown::ENTRY, answer)
            })
            .map_err(|(counted, why)| DestroyError::of(why, counted, |counted| Self { counted }))
    }

    /// How many counts are held: this one, its clones, and its devices.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// `UNINITIALIZED` in a process that did not start the library, whose connection to the
    /// driver is its parent's.
    fn here(&self, w: &W, entry: &'static str) -> Result<(), CallError> {
        if self.counted.creator().has_current_pid(w) {
            Ok(())
        } else {
            check(entry, nvmlReturn_t::UNINITIALIZED)
        }
    }
}

impl<W: World> Clone for Session<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Session<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("counts", &self.counts())
            .finish()
    }
}

/// How much of a device's BAR1 there is, in bytes.
///
/// BAR1 is the window of the card's PCI address space through which the processor and other
/// devices (a network card, over a dma-buf) reach the card's memory. What it has free bounds
/// how much more memory can be reached so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bar1 {
    /// The window's size.
    pub total: u64,
    /// How much of it is not mapped. Any process may take some of it at any moment.
    pub free: u64,
}

/// A device of a [`Session`], which it holds a count of.
pub struct Device<W: World> {
    raw: abi::nvmlDevice_t,
    session: Session<W>,
}

// SAFETY: the library may be called from any thread, and its handle for a device is a name.
unsafe impl<W: World> Send for Device<W> {}
// SAFETY: as above: `&Device` only passes the handle to calls that may run at once.
unsafe impl<W: World> Sync for Device<W> {}

impl<W: World> Device<W> {
    /// The device's BAR1, read now.
    ///
    /// # Errors
    ///
    /// `NOT_SUPPORTED` where the device has none to report; `UNINITIALIZED` in a forked child,
    /// where no call is made; otherwise the library's refusal (`GPU_IS_LOST`).
    pub fn bar1<T>(&self, lib: &Bound<W, T>) -> Result<Bar1, CallError>
    where
        T: Binds<nvmlDeviceGetBAR1MemoryInfo>,
    {
        let entry = nvmlDeviceGetBAR1MemoryInfo::ENTRY;
        self.session.here(lib.world(), entry)?;
        let mut memory = abi::nvmlBAR1Memory_t::default();
        // SAFETY: the device is the started library's, which its count keeps started, and
        // `memory` is valid for the write.
        check(entry, unsafe {
            lib.nvmlDeviceGetBAR1MemoryInfo(self.raw, &raw mut memory)
        })?;
        Ok(Bar1 {
            total: memory.bar1Total,
            free: memory.bar1Free,
        })
    }

    /// The library's handle, for calls this crate does not have. It stays valid while `self`
    /// lives.
    #[must_use]
    pub fn as_raw(&self) -> abi::nvmlDevice_t {
        self.raw
    }
}

impl<W: World> fmt::Debug for Device<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Device")
            .field("raw", &self.raw)
            .finish_non_exhaustive()
    }
}

/// A UUID as the library takes it, `GPU-` and 8-4-4-4-12 hex digits, and its NUL.
struct Name {
    bytes: [u8; 41],
    len: usize,
}

impl Name {
    fn of(uuid: [u8; 16]) -> Self {
        let mut name = Self {
            bytes: [0; 41],
            len: 0,
        };
        let u = u128::from_be_bytes(uuid);
        write!(
            name,
            "GPU-{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
            u >> 96,
            (u >> 80) & 0xffff,
            (u >> 64) & 0xffff,
            (u >> 48) & 0xffff,
            u & 0xffff_ffff_ffff,
        )
        .expect("40 characters, whatever the bytes");
        name
    }
}

impl Write for Name {
    /// Keeps the last byte for the NUL.
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.len + s.len();
        let room = self.bytes[..40].get_mut(self.len..end).ok_or(fmt::Error)?;
        room.copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Name;

    #[test]
    fn a_uuid_is_written_as_the_library_takes_it() {
        let name = Name::of(core::array::from_fn(|i| u8::try_from(i * 17).unwrap()));
        assert_eq!(&name.bytes, b"GPU-00112233-4455-6677-8899-aabbccddeeff\0");
        let most = Name::of([0xff; 16]);
        assert_eq!(&most.bytes[32..], b"ffffffff\0");
    }
}
