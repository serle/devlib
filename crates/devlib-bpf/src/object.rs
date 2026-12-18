//! A loaded BPF object, owned: [`Object`], declared by an [`ObjectSpec`]; and a
//! [`Program`] of it, borrowed.

use core::cell::Cell;
use core::ffi::CStr;
use core::fmt;
use core::marker::PhantomData;
use core::ptr::{NonNull, null};

use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{
    Bound, bpf_map__key_size, bpf_map__max_entries, bpf_map__set_max_entries, bpf_map__type,
    bpf_map__value_size, bpf_object__close, bpf_object__find_map_by_name,
    bpf_object__find_program_by_name, bpf_object__load, bpf_object__open_mem,
};
use crate::error::{CallError, CreateError, MapError};
use crate::map::{Map, XskMap};

/// An object, declared: its bytes, and what is known only when it is loaded.
pub struct ObjectSpec<'a> {
    /// The object file's bytes: an ELF file of BPF programs and map definitions. libbpf
    /// copies what it keeps.
    pub bytes: &'a [u8],
    /// The object's name, which the kernel shows for its maps; `None` for one libbpf makes
    /// of the buffer's address. Cut to 15 bytes.
    pub name: Option<&'a CStr>,
    /// Maps whose length is set before the load, each by its name: a socket map gets one
    /// slot per receive queue, which the object file cannot know.
    pub sizes: &'a [(&'a CStr, u32)],
    /// Where the kernel writes why it refused a program. After a load that failed with
    /// `EACCES` it holds the verifier's text, as a C string; otherwise it is left as it was
    /// or holds an empty string. `None` sends the text to libbpf's printer.
    pub log: Option<&'a mut [u8]>,
}

impl fmt::Debug for ObjectSpec<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjectSpec")
            .field("bytes", &self.bytes.len())
            .field("name", &self.name)
            .field("sizes", &self.sizes)
            .field("log", &self.log.as_ref().map(|log| log.len()))
            .finish()
    }
}

/// A loaded object, owned: its programs are in the kernel, its maps exist, and it is closed
/// when dropped.
///
/// At the drop:
///
/// - in the process that loaded it, `bpf_object__close`: the call is told to the world and
///   always made. A program a [`Link`](crate::Link) still holds attached stays attached;
/// - in a forked child, nothing.
///
/// A [`Program`], a [`Map`] and an [`XskMap`] borrow their object, so none is used after it
/// is closed:
///
/// ```compile_fail,E0505
/// use devlib_bpf::{Object, Program};
/// fn wrong_order<W: worldports::World>(
///     object: Object<W>,
///     find: impl for<'o> Fn(&'o Object<W>) -> Program<'o>,
/// ) {
///     let program = find(&object);
///     drop(object); // refused: `program` still borrows it
///     let _ = program.as_ptr();
/// }
/// ```
///
/// It may be sent to another thread, and is used by one at a time: libbpf does not lock an
/// object, so the type is not `Sync`.
///
/// ```compile_fail,E0277
/// fn shared<W: worldports::World + Sync>(object: &devlib_bpf::Object<W>) {
///     std::thread::scope(|s| { s.spawn(move || { let _ = object.as_ptr(); }); });
/// }
/// ```
///
/// Neither `Copy` nor `Clone`: one value, one object, used by one thread at a time. A
/// [`MapMemory`](crate::MapMemory) holds a count of the object too, and reads none of libbpf's
/// memory after it is made.
pub struct Object<W: World> {
    counted: Counted<Loaded<W>>,
    /// libbpf does not lock an object: one thread at a time.
    not_sync: PhantomData<Cell<()>>,
}

/// The loaded object an [`Object`] counts.
pub(crate) struct Loaded<W: World> {
    raw: NonNull<abi::bpf_object>,
    close: Bound<W, One<bpf_object__close>>,
}

// SAFETY: an object is libbpf's own memory and the kernel's descriptors; nothing of it
// belongs to the thread that loaded it. `Loaded` is reached only through its `Counted`, inside
// an `Object` (not `Sync`) or a `MapMemory`, which reads none of libbpf's memory after it is
// made; the counted end closes it once.
unsafe impl<W: World> Send for Loaded<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Loaded<W> {}

impl<W: World> Undo for Loaded<W> {
    const WHAT: &str = "bpf_object";
    type World = W;
    fn world(&self) -> &W {
        self.close.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the object is open, its last count is going, and nothing found in it is
        // left: each borrowed an `Object` holding a count, or holds one.
        unsafe { self.close.always().bpf_object__close(self.raw.as_ptr()) };
        Undone::Done
    }
}

impl<W: World> Object<W> {
    /// Opens the object `spec` declares, sets the lengths it names, and loads it: every map
    /// is created and every program passes the kernel's verifier, or nothing is left.
    ///
    /// # Errors
    ///
    /// The step that failed, as [`CreateError::entry`] names it, with libbpf's code; what was
    /// opened is closed, and the spec comes back in the error. `bpf_object__open_mem`:
    /// `EINVAL` for no bytes, `FORMAT` for bytes that are no BPF object.
    /// `bpf_object__find_map_by_name`: `ENOENT`, `sizes` names a map the object lacks.
    /// `bpf_object__load`: `EPERM`, the process may not load programs; `EACCES`, the verifier
    /// refused a program, and `log` holds its reasons; `ENOSPC`, `log` is too small for them.
    ///
    /// # Safety
    ///
    /// The bytes are an object the caller trusts: libbpf parses them with libelf, and does
    /// not defend against a hostile file. No other thread changes libbpf's printer during
    /// the call.
    #[track_caller]
    pub unsafe fn new<'a, T>(
        lib: &Bound<W, T>,
        spec: ObjectSpec<'a>,
    ) -> Result<Self, CreateError<ObjectSpec<'a>>>
    where
        T: Binds<bpf_object__open_mem>
            + Binds<bpf_object__find_map_by_name>
            + Binds<bpf_map__set_max_entries>
            + Binds<bpf_object__load>
            + Binds<bpf_object__close>,
    {
        let mut spec = spec;
        let mut opts = abi::bpf_object_open_opts::sized();
        opts.object_name = spec.name.map_or(null(), CStr::as_ptr);
        if let Some(log) = spec.log.as_deref_mut() {
            opts.kernel_log_buf = log.as_mut_ptr().cast();
            opts.kernel_log_size = log.len();
        }
        // SAFETY: the bytes are valid for the call and trusted by the caller's contract; the
        // options are live, the name is a C string, and the log buffer is exclusively
        // borrowed by `spec` until this function returns, which is after the load.
        let raw = unsafe {
            lib.bpf_object__open_mem(
                spec.bytes.as_ptr().cast(),
                spec.bytes.len(),
                &raw const opts,
            )
        };
        let Some(raw) = NonNull::new(raw) else {
            let source = std::io::Error::last_os_error();
            return Err(CreateError {
                entry: bpf_object__open_mem::ENTRY,
                spec,
                source,
            });
        };
        // From here the object is owned: a failure below closes it as the value drops.
        let this = Self {
            counted: Counted::new(Loaded {
                raw,
                close: lib.only::<bpf_object__close>(),
            }),
            not_sync: PhantomData,
        };
        if let Err(e) = this.prepare(lib, spec.sizes) {
            return Err(CreateError {
                entry: e.entry,
                spec,
                source: e.source,
            });
        }
        Ok(this)
    }

    /// Sets each length, then loads.
    #[track_caller]
    fn prepare<T>(&self, lib: &Bound<W, T>, sizes: &[(&CStr, u32)]) -> Result<(), CallError>
    where
        T: Binds<bpf_object__find_map_by_name>
            + Binds<bpf_map__set_max_entries>
            + Binds<bpf_object__load>,
    {
        for &(name, length) in sizes {
            // SAFETY: the object is open and this thread's; the name is a C string.
            let map = unsafe {
                lib.bpf_object__find_map_by_name(self.counted.raw.as_ptr(), name.as_ptr())
            };
            if map.is_null() {
                return Err(CallError::errno(bpf_object__find_map_by_name::ENTRY));
            }
            // SAFETY: the map was just found in the open object.
            let set = unsafe { lib.bpf_map__set_max_entries(map, length) };
            if set < 0 {
                return Err(CallError::negated(bpf_map__set_max_entries::ENTRY, set));
            }
        }
        // SAFETY: the object is open, not yet loaded, and this thread's.
        let loaded = unsafe { lib.bpf_object__load(self.counted.raw.as_ptr()) };
        if loaded < 0 {
            return Err(CallError::negated(bpf_object__load::ENTRY, loaded));
        }
        Ok(())
    }

    /// The raw object, never null, for the calls not wrapped here. Never pass it to
    /// `bpf_object__close`: drop the `Object` instead.
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::bpf_object {
        self.counted.raw.as_ptr()
    }

    /// The object's program of that name: the function's name in the source, not its
    /// section's.
    ///
    /// # Errors
    ///
    /// `ENOENT`: the object has no such program.
    #[track_caller]
    pub fn program<T>(&self, lib: &Bound<W, T>, name: &CStr) -> Result<Program<'_>, CallError>
    where
        T: Binds<bpf_object__find_program_by_name>,
    {
        // SAFETY: the object is live and this thread's; the name is a C string.
        let raw = unsafe {
            lib.bpf_object__find_program_by_name(self.counted.raw.as_ptr(), name.as_ptr())
        };
        match NonNull::new(raw) {
            Some(raw) => Ok(Program {
                raw,
                object: PhantomData,
            }),
            None => Err(CallError::errno(bpf_object__find_program_by_name::ENTRY)),
        }
    }

    /// The object's map of that name, with its kind, sizes and length read once.
    ///
    /// # Errors
    ///
    /// `ENOENT`: the object has no such map.
    #[track_caller]
    pub fn map<T>(&self, lib: &Bound<W, T>, name: &CStr) -> Result<Map<'_>, CallError>
    where
        T: Binds<bpf_object__find_map_by_name>
            + Binds<bpf_map__type>
            + Binds<bpf_map__key_size>
            + Binds<bpf_map__value_size>
            + Binds<bpf_map__max_entries>,
    {
        // SAFETY: the object is live and this thread's; the name is a C string.
        let raw =
            unsafe { lib.bpf_object__find_map_by_name(self.counted.raw.as_ptr(), name.as_ptr()) };
        let Some(raw) = NonNull::new(raw) else {
            return Err(CallError::errno(bpf_object__find_map_by_name::ENTRY));
        };
        let map = raw.as_ptr();
        // SAFETY: the map was just found in the live object; the call only reads it. The
        // three after it are the same.
        let kind = unsafe { lib.bpf_map__type(map) };
        // SAFETY: as above.
        let key_size = unsafe { lib.bpf_map__key_size(map) };
        // SAFETY: as above.
        let value_size = unsafe { lib.bpf_map__value_size(map) };
        // SAFETY: as above.
        let max_entries = unsafe { lib.bpf_map__max_entries(map) };
        Ok(Map {
            raw,
            kind,
            key_size,
            value_size,
            max_entries,
            object: PhantomData,
        })
    }

    /// The object's map of that name, as a map of `AF_XDP` sockets: the only way to an
    /// [`XskMap`].
    ///
    /// # Errors
    ///
    /// `ENOENT`, the object has no such map ([`MapError::Call`]); or the map is of another
    /// kind, or its keys or values are not four bytes ([`MapError::NotSocketMap`]).
    #[track_caller]
    pub fn xsk_map<T>(&self, lib: &Bound<W, T>, name: &CStr) -> Result<XskMap<'_>, MapError>
    where
        T: Binds<bpf_object__find_map_by_name>
            + Binds<bpf_map__type>
            + Binds<bpf_map__key_size>
            + Binds<bpf_map__value_size>
            + Binds<bpf_map__max_entries>,
    {
        XskMap::of(self.map(lib, name)?)
    }

    /// How many counts are held: this one, and each [`MapMemory`](crate::MapMemory) of it.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// The process that loaded it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// The count a [`MapMemory`](crate::MapMemory) keeps.
    pub(crate) fn hold(&self) -> Counted<Loaded<W>> {
        self.counted.clone()
    }
}

impl<W: World> fmt::Debug for Object<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Object")
            .field("raw", &self.counted.raw)
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}

/// A program of a loaded object, borrowed: what a [`Link`](crate::Link) attaches.
///
/// It is a handle and nothing more, so it is `Copy`; it borrows its [`Object`], and is
/// neither `Send` nor `Sync`, as the object is not shared.
#[derive(Clone, Copy)]
pub struct Program<'o> {
    raw: NonNull<abi::bpf_program>,
    object: PhantomData<&'o abi::bpf_object>,
}

impl Program<'_> {
    /// The raw program, never null, for the calls not wrapped here.
    #[must_use]
    pub const fn as_ptr(&self) -> *mut abi::bpf_program {
        self.raw.as_ptr()
    }
}

impl fmt::Debug for Program<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Program").field("raw", &self.raw).finish()
    }
}
