//! `TableLoader`: a loader double over tables of Rust functions, which a test places in a world
//! with `parts! { loader: … }`, that world keeping its own cache.
//!
//! Each library is one synthetic object, the main program is object 0, and every token carries
//! this loader's own [`Issuer`], so the double keeps the `Loader` coherence rules for its tables:
//! an address a lookup answers is found again by `object_at` in the object of the library it
//! came from, a token of another loader is refused with a panic, and nothing is in the global
//! scope (every library is opened `LOCAL`).

use core::ffi::{CStr, c_void};
use core::ptr::{self, NonNull};
use std::ffi::CString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use worldports::{
    Issuer, Library, LoadFailure, LoadFlags, LoadedObject, Loader, Scheduled, Threads,
};

/// One library's exports: each name and the address of the function it stands for.
type Exports = Vec<(CString, usize)>;

/// A loader whose libraries are tables of Rust functions: a test's world for a library the
/// machine does not have.
///
/// A test places it in a world with `worldports_host::parts! { loader: .. }`; that world keeps
/// its own bindings. Each library is one object of its own, opened local, and nothing is in the
/// global scope.
#[derive(Clone, Debug)]
pub struct TableLoader {
    issuer: Issuer,
    /// The libraries by soname; library `i` is object `i + 1`.
    libraries: Arc<Vec<(&'static CStr, Exports)>>,
    /// The libraries opened so far, by index, in open order: the link map after the main
    /// program. Shared by the loader's clones, as one process's link map is.
    opened: Arc<Mutex<Vec<usize>>>,
}

// No call of a table waits, so any threads part schedules it.
impl<T: Threads> Scheduled<T> for TableLoader {}

impl Default for TableLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl TableLoader {
    /// A loader with no library: every `open` answers `Absent`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            issuer: Issuer::fresh(),
            libraries: Arc::new(Vec::new()),
            opened: Arc::default(),
        }
    }

    /// Adds the library `soname`, exporting each `(name, function)`.
    ///
    /// # Safety
    ///
    /// Each address is the definition of its name for this world: a function of the signature
    /// the library's declaration reads or calls that name at, alive for the rest of the process
    /// (a Rust `fn` item is). devlib calls what a lookup answers, which is what `Loader`'s
    /// `# Safety` lets it do; this is how the double keeps that promise.
    #[must_use]
    pub unsafe fn library(
        mut self,
        soname: &'static CStr,
        exports: &[(&CStr, *const c_void)],
    ) -> Self {
        let exports = exports
            .iter()
            .map(|(name, f)| ((*name).to_owned(), f.addr()))
            .collect();
        Arc::make_mut(&mut self.libraries).push((soname, exports));
        self
    }

    /// The index of `lib`'s library, after refusing a token another loader issued.
    fn index(&self, lib: Library) -> Option<usize> {
        assert_eq!(
            lib.issuer(),
            self.issuer,
            "TableLoader was given another world's library: a token is answered by its issuer"
        );
        lib.raw().checked_sub(1)
    }

    fn object(&self, raw: usize) -> LoadedObject {
        let name = raw.checked_sub(1).map(|i| self.libraries[i].0);
        LoadedObject::new(raw, self.issuer, name)
    }

    /// The libraries opened so far, in open order.
    fn opened(&self) -> Vec<usize> {
        self.opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

// SAFETY: every address a lookup answers is one `library` was given, whose caller promised it is
// a function of the signature devlib reads or calls that name at, and a Rust function lives for
// the process; a name not listed answers `None`. `global_symbol` and its versioned form keep the
// default, `None`: nothing is in the global scope.
unsafe impl Loader for TableLoader {
    fn issuer(&self) -> Issuer {
        self.issuer
    }

    unsafe fn open(&self, soname: &CStr, flags: LoadFlags) -> Result<Library, LoadFailure> {
        let _ = flags;
        let Some(i) = self.libraries.iter().position(|(s, _)| *s == soname) else {
            return Err(LoadFailure::Absent {
                soname: soname.to_owned(),
                reason: format!(
                    "{}: cannot open shared object file: No such file or directory",
                    soname.to_string_lossy()
                ),
            });
        };
        let mut opened = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
        if !opened.contains(&i) {
            opened.push(i);
        }
        Ok(Library::new(i + 1, self.issuer))
    }

    fn in_process(&self, soname: &CStr) -> Option<Library> {
        let i = self.libraries.iter().position(|(s, _)| *s == soname)?;
        self.opened()
            .contains(&i)
            .then(|| Library::new(i + 1, self.issuer))
    }

    fn main_program(&self) -> Library {
        Library::new(0, self.issuer)
    }

    fn symbol(&self, lib: Library, name: &CStr) -> Option<NonNull<c_void>> {
        let (_, exports) = &self.libraries[self.index(lib)?];
        let &(_, addr) = exports.iter().find(|(n, _)| n.as_c_str() == name)?;
        NonNull::new(ptr::with_exposed_provenance_mut(addr))
    }

    fn object_of(&self, lib: Library) -> LoadedObject {
        let raw = self.index(lib).map_or(0, |i| i + 1);
        self.object(raw)
    }

    fn object_at(&self, addr: NonNull<c_void>) -> Option<LoadedObject> {
        // Only an opened library is mapped.
        let i = self.opened().into_iter().find(|&i| {
            self.libraries[i]
                .1
                .iter()
                .any(|&(_, a)| a == addr.addr().get())
        })?;
        Some(self.object(i + 1))
    }

    fn is_undefined_at(&self, addr: NonNull<c_void>) -> bool {
        let _ = addr;
        false
    }

    /// A library's file is its soname, as a loader records a library it found by name.
    fn file_of(&self, obj: LoadedObject) -> Option<PathBuf> {
        assert_eq!(
            obj.issuer(),
            self.issuer,
            "TableLoader was given another world's object: a token is answered by its issuer"
        );
        let i = obj.raw().checked_sub(1)?;
        Some(PathBuf::from(self.libraries[i].0.to_str().ok()?))
    }

    fn link_map(&self) -> Vec<LoadedObject> {
        let opened = self.opened().into_iter().map(|i| self.object(i + 1));
        core::iter::once(self.object(0)).chain(opened).collect()
    }
}
