//! A map's memory, shared with the process: [`MapMemory`], an array declared `BPF_F_MMAPABLE`
//! or an arena, answered as a raw range.
//!
//! The kernel's programs write the values at any moment (an XDP program on every packet), so
//! the range is never a slice: every access the process makes is an atomic of the value's
//! width, made through [`MapMemory::as_ptr`] (`AtomicU64::from_ptr`, say). A Rust reference to
//! the bytes would be a data race reachable from safe code.

use core::ffi::CStr;
use core::fmt;
use core::ptr::NonNull;

use devlib::{Binds, Counted};
use worldports::{Call, LibraryFd, MapFlags, Mapping, MappingOf, Os, Prot, World};

use crate::abi;
use crate::catalogue::{
    Bound, bpf_map__fd, bpf_map__initial_value, bpf_map__map_flags, bpf_map__max_entries,
    bpf_map__type, bpf_map__value_size, bpf_object__find_map_by_name,
};
use crate::error::{CallError, MapError};
use crate::object::{Loaded, Object};

/// `BPF_F_MMAPABLE`: an array whose values the process may map.
pub const BPF_F_MMAPABLE: u32 = 1 << 10;

/// `BPF_F_SEGV_ON_FAULT`: an arena in which the process's access to a page no program has
/// allocated, or one a program has freed, is a `SIGSEGV`.
pub const BPF_F_SEGV_ON_FAULT: u32 = 1 << 17;

/// Where the range came from.
enum Run<W: World> {
    /// The process's own mapping of an array's descriptor, unmapped when dropped.
    Mapped(MappingOf<W>),
    /// libbpf's mapping of an arena, made at load and unmapped when the object closes.
    Libbpf { at: NonNull<u8>, len: usize },
}

/// A map's memory, shared with the process: the values of an array declared
/// `BPF_F_MMAPABLE`, or the pages of an arena, as a raw range.
///
/// It holds a count of its [`Object`], so the map and an arena's mapping stay while it lives.
/// An array's range is this value's own mapping, unmapped when it drops; an arena's is
/// libbpf's, unmapped when the object's last count goes.
///
/// - Every access is an atomic of the value's width: the kernel's programs write the same
///   values at will, and no slice of the range is ever made.
/// - An arena's pages are allocated by a program, or by the process's first touch, and a program
///   may free them: the process's next access to a freed page faults in a new one, zeroed, with no
///   error, so the old value is gone (measured on Linux 7.0). An arena declared
///   [`BPF_F_SEGV_ON_FAULT`] faults there instead, so its range is never valid as a whole: it is
///   refused.
/// - No device reaches the range: it is for the process and the kernel's programs only.
pub struct MapMemory<W: World> {
    run: Run<W>,
    /// Kept for the map, and an arena's mapping: dropped after `run`.
    object: Counted<Loaded<W>>,
}

// SAFETY: the range is shared memory reached only through raw pointers the caller turns into
// atomics; the count is of a `Loaded`, itself `Send` and `Sync`, and nothing of libbpf's is
// read after the value is made.
unsafe impl<W: World> Send for MapMemory<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for MapMemory<W> {}

impl<W: World> MapMemory<W> {
    /// The range's first byte: aligned to a page, and valid while this value lives (it holds
    /// the object's count, which keeps the map and the mapping).
    #[must_use]
    pub fn as_ptr(&self) -> NonNull<u8> {
        match &self.run {
            Run::Mapped(mapping) => NonNull::new(mapping.as_ptr()).unwrap_or(NonNull::dangling()),
            Run::Libbpf { at, .. } => *at,
        }
    }

    /// Its length in bytes: whole pages.
    #[must_use]
    pub fn len(&self) -> usize {
        match &self.run {
            Run::Mapped(mapping) => mapping.len(),
            Run::Libbpf { len, .. } => *len,
        }
    }

    /// Never: a map's memory has at least a page.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many counts of the object are held, this one included.
    #[must_use]
    pub fn object_counts(&self) -> usize {
        self.object.counts()
    }
}

impl<W: World> fmt::Debug for MapMemory<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MapMemory")
            .field("at", &self.as_ptr())
            .field("len", &self.len())
            .finish_non_exhaustive()
    }
}

impl<W: World> Object<W> {
    /// The memory of the object's map of that name, shared with the process: an array
    /// declared `BPF_F_MMAPABLE` is mapped from its descriptor (its values, each rounded up to
    /// 8 bytes, the whole rounded up to pages); an arena answers libbpf's own mapping.
    ///
    /// # Errors
    ///
    /// `ENOENT`, the object has no such map ([`MapError::Call`]); a map of another kind, an
    /// array not declared mappable, or an arena declared [`BPF_F_SEGV_ON_FAULT`]
    /// ([`MapError::NotMappable`]), before any mapping; the kernel's refusal of the mapping.
    #[track_caller]
    pub fn map_memory<T>(&self, lib: &Bound<W, T>, name: &CStr) -> Result<MapMemory<W>, MapError>
    where
        T: Binds<bpf_object__find_map_by_name>
            + Binds<bpf_map__type>
            + Binds<bpf_map__map_flags>
            + Binds<bpf_map__value_size>
            + Binds<bpf_map__max_entries>
            + Binds<bpf_map__fd>
            + Binds<bpf_map__initial_value>,
    {
        // SAFETY: the object is live and this thread's; the name is a C string.
        let map = unsafe { lib.bpf_object__find_map_by_name(self.as_ptr(), name.as_ptr()) };
        if map.is_null() {
            return Err(CallError::errno(bpf_object__find_map_by_name::ENTRY).into());
        }
        // SAFETY: the map was just found in the live object; each call only reads it.
        let kind = unsafe { lib.bpf_map__type(map) };
        // SAFETY: as above.
        let flags = unsafe { lib.bpf_map__map_flags(map) };
        let page = lib.world().os().page_size().get();
        let run = if kind == abi::bpf_map_type::ARRAY && flags & BPF_F_MMAPABLE != 0 {
            // SAFETY: as above.
            let value = unsafe { lib.bpf_map__value_size(map) };
            // SAFETY: as above.
            let entries = unsafe { lib.bpf_map__max_entries(map) };
            let len = (value as usize)
                .next_multiple_of(8)
                .saturating_mul(entries as usize)
                .next_multiple_of(page);
            // SAFETY: as above.
            let fd = unsafe { lib.bpf_map__fd(map) };
            if fd < 0 {
                return Err(CallError::negated(bpf_map__fd::ENTRY, fd).into());
            }
            // SAFETY: the descriptor is the loaded object's, open until it is closed, which
            // is after this borrow: `self` is borrowed for the call.
            let borrowed = unsafe { LibraryFd::borrow_raw(fd) };
            let mapping = lib
                .world()
                .os()
                .mmap_file(&borrowed, 0, len, Prot::READ_WRITE, MapFlags::SHARED)
                .map_err(|source| CallError {
                    entry: "os.mmap_file",
                    source,
                })?;
            Run::Mapped(mapping)
        } else if kind == abi::bpf_map_type::ARENA && flags & BPF_F_SEGV_ON_FAULT == 0 {
            // libbpf answers the size of the object's arena globals through `psize`, not the
            // arena's: the mapping is the map's length in pages.
            let mut globals = 0;
            // SAFETY: the map is the loaded object's; `globals` is valid for the write.
            let at = unsafe { lib.bpf_map__initial_value(map, &raw mut globals) };
            let Some(at) = NonNull::new(at.cast::<u8>()) else {
                return Err(MapError::NotMappable { kind, flags });
            };
            // SAFETY: as above.
            let pages = unsafe { lib.bpf_map__max_entries(map) };
            let len = (pages as usize).saturating_mul(page);
            Run::Libbpf { at, len }
        } else {
            return Err(MapError::NotMappable { kind, flags });
        };
        Ok(MapMemory {
            run,
            object: self.hold(),
        })
    }
}
