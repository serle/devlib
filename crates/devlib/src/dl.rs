//! The dynamic loader's calls, through the world's loader (`worldports::Loader`): the one module in
//! the build that opens a library or looks a symbol up. Nothing here closes a library: a
//! bound library stays mapped for the life of the process, and the loader's
//! tokens are never closed. Each lookup carries its own `#[expect]` of the ban, so no
//! other call in this module escapes it.

use core::ffi::{CStr, c_void};
use core::ptr::NonNull;
use std::path::PathBuf;

use worldports::{LoadFailure, LoadFlags, Loader};

/// A loader handle: the world's token for a library it loaded or found. `Copy`, never closed.
pub(crate) type Handle = worldports::Library;

/// A loaded object, by the loader's identity for it, which no file name or path can fake. Compared,
/// never dereferenced.
pub(crate) type Object = worldports::LoadedObject;

/// Where a lookup searches.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Scope {
    /// `RTLD_DEFAULT`: the process's global scope, in search order (preloads first).
    Process,
    /// One handle: its object and that object's dependencies; for the main program's handle,
    /// the global scope.
    In(Handle),
}

/// The library `name` already in the link map (`dlopen(RTLD_NOLOAD)`): nothing is loaded.
pub(crate) fn mapped(l: &impl Loader, name: &CStr) -> Option<Handle> {
    l.in_process(name)
}

/// Opens `name`, local to devlib (`RTLD_NOW | RTLD_LOCAL`): its symbols join no other object's
/// lookups. On failure, the loader's reason: the soname not found, a dependency missing, a wrong
/// ELF class, a constructor that failed.
pub(crate) fn open(l: &impl Loader, name: &CStr) -> Result<Handle, LoadFailure> {
    #[expect(clippy::disallowed_methods, reason = "devlib's dlopen of a library")]
    // SAFETY: `name` is a soname a devlib declaration names: a vendor's driver library, built to
    // be loaded at run time and loaded as its vendor documents (`NOW | LOCAL`), which is what
    // binding a library means. Its initialisers are the vendor's; its symbols
    // are used only through the declaration's readers and the consumers' typed tables.
    unsafe {
        l.open(name, LoadFlags::standard())
    }
}

/// Opens `members` as one set, local to devlib (`RTLD_NOW | RTLD_LOCAL`): each resolves its
/// names against all of them, and their symbols join no other object's lookups. For files that
/// use each other's symbols and record none of it, so that no one of them opens alone. On
/// failure nothing is loaded: the loader's reason names a member found nowhere, or the first
/// member for any other failure.
pub(crate) fn open_set(l: &impl Loader, members: &[&CStr]) -> Result<Handle, LoadFailure> {
    #[expect(
        clippy::disallowed_methods,
        reason = "devlib's dlopen of a library's set"
    )]
    // SAFETY: `members` are the sonames and the needed files of one devlib declaration: one
    // vendor's driver libraries and the files they use, built to be linked into one program
    // and listed in the order the vendor's link line gives them, loaded `NOW | LOCAL`. Their
    // initialisers are the vendor's; their symbols are used only through the declaration's
    // readers and the consumers' typed tables.
    unsafe {
        l.open_set(members, LoadFlags::standard())
    }
}

/// Opens `name` into the global scope (`RTLD_NOW | RTLD_GLOBAL`): a test seam over devlib's own
/// fixture libraries only.
#[cfg(feature = "fixtures")]
pub(crate) fn open_global(l: &impl Loader, name: &CStr) -> Result<Handle, LoadFailure> {
    #[expect(clippy::disallowed_methods, reason = "devlib's dlopen of a fixture")]
    // SAFETY: `name` is one of devlib's own C fixture libraries (tests/fixtures/c), built to be
    // loaded at run time, with no initialiser and no thread-local storage.
    unsafe {
        l.open(name, LoadFlags::NOW | LoadFlags::GLOBAL)
    }
}

/// The main program's handle, `dlopen(NULL)`: the executable, whose lookups search the global
/// scope.
pub(crate) fn main_program(l: &impl Loader) -> Handle {
    l.main_program()
}

/// `dlsym(scope, name)`.
pub(crate) fn sym(l: &impl Loader, scope: Scope, name: &CStr) -> Option<NonNull<c_void>> {
    match scope {
        Scope::Process => {
            #[expect(clippy::disallowed_methods, reason = "devlib's symbol lookup")]
            let found = l.global_symbol(name);
            found
        }
        Scope::In(h) => {
            #[expect(clippy::disallowed_methods, reason = "devlib's symbol lookup")]
            let found = l.symbol(h, name);
            found
        }
    }
}

/// `dlvsym(scope, name, node)`: the definition of `name` at exactly the version node `node`.
pub(crate) fn vsym(
    l: &impl Loader,
    scope: Scope,
    name: &CStr,
    node: &CStr,
) -> Option<NonNull<c_void>> {
    match scope {
        Scope::Process => {
            #[expect(
                clippy::disallowed_methods,
                reason = "devlib's versioned symbol lookup"
            )]
            let found = l.global_versioned_symbol(name, node);
            found
        }
        Scope::In(h) => {
            #[expect(
                clippy::disallowed_methods,
                reason = "devlib's versioned symbol lookup"
            )]
            let found = l.versioned_symbol(h, name, node);
            found
        }
    }
}

/// The object that contains `addr`.
pub(crate) fn object_at(l: &impl Loader, addr: NonNull<c_void>) -> Option<Object> {
    l.object_at(addr)
}

/// Whether the symbol at `addr` is undefined in its object (`SHN_UNDEF`): a non-PIE
/// executable's canonical PLT entry for a function it takes the address of, which
/// `dlsym(RTLD_DEFAULT, …)` answers in place of the library's definition (probe
/// `f7-w6/syment.out`).
pub(crate) fn undefined_at(l: &impl Loader, addr: NonNull<c_void>) -> bool {
    l.is_undefined_at(addr)
}

/// The object a handle names.
pub(crate) fn object_of(l: &impl Loader, handle: Handle) -> Object {
    l.object_of(handle)
}

/// Whether `addr` lies in the executable, by object.
pub(crate) fn in_executable(l: &impl Loader, addr: NonNull<c_void>) -> bool {
    object_at(l, addr) == Some(object_of(l, main_program(l)))
}

/// The file the object containing `addr` was loaded from, as the loader recorded it: the path
/// it was opened by, which may be a link and may be relative; `None` for the executable.
#[cfg(any(test, feature = "fixtures"))]
pub(crate) fn file_at(l: &impl Loader, addr: NonNull<c_void>) -> Option<PathBuf> {
    l.file_of(object_at(l, addr)?)
}

/// The files of every object the process holds, in load order, as the loader recorded them;
/// the executable, which has none, left out, and so is the list object a set was opened
/// through, which is a memory file under `/proc/self/fd/` and no library.
pub(crate) fn mapped_files(l: &impl Loader) -> Vec<PathBuf> {
    l.link_map()
        .into_iter()
        .filter_map(|o| l.file_of(o))
        .filter(|f| !f.starts_with("/proc/self/fd"))
        .collect()
}

/// The file the kernel maps at `addr`: an absolute path with its links resolved, whatever path
/// and working directory the loader opened it by. `None` for an anonymous
/// mapping or an address nothing maps.
pub(crate) fn mapped_file_at(l: &impl Loader, addr: NonNull<c_void>) -> Option<PathBuf> {
    l.mapped_file_at(addr)
}

/// The name of the exported symbol at or below `addr`, as `dladdr` reports it.
#[cfg(any(test, feature = "fixtures"))]
pub(crate) fn symbol_at(l: &impl Loader, addr: NonNull<c_void>) -> Option<String> {
    l.symbol_at(addr)
        .map(|name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use worldports_host::DlLoader;

    use super::{Scope, main_program, mapped, object_at, object_of, sym, vsym};

    const L: DlLoader = DlLoader;

    #[cfg_attr(
        miri,
        ignore = "calls the dynamic loader (dlopen, dlsym, dl_iterate_phdr), which Miri cannot run"
    )]
    #[test]
    fn libc_is_in_the_link_map_and_its_symbols_are_its_own() {
        let libc = mapped(&L, c"libc.so.6").expect("libc is mapped");
        let f = sym(&L, Scope::In(libc), c"gnu_get_libc_version").expect("glibc exports it");
        assert_eq!(object_at(&L, f), Some(object_of(&L, libc)));
        let g = sym(&L, Scope::Process, c"gnu_get_libc_version").expect("in the global scope");
        assert_eq!(f, g);
        let exe = main_program(&L);
        assert_ne!(object_of(&L, exe), object_of(&L, libc));
        assert!(vsym(&L, Scope::In(libc), c"memcpy", c"GLIBC_2.14").is_some());
        assert!(vsym(&L, Scope::In(libc), c"memcpy", c"GLIBC_99.0").is_none());
        assert!(mapped(&L, c"libdevlib-absent.so.9").is_none());
    }

    #[cfg_attr(
        miri,
        ignore = "calls the dynamic loader (dlopen, dladdr), which Miri cannot run"
    )]
    #[test]
    fn the_name_a_symbol_has() {
        let libc = mapped(&L, c"libc.so.6").expect("libc is mapped");
        let f = sym(&L, Scope::In(libc), c"gnu_get_libc_version").expect("glibc exports it");
        let name = super::symbol_at(&L, f);
        assert_eq!(name.as_deref(), Some("gnu_get_libc_version"));
        let file = super::file_at(&L, f).expect("a shared object has a file");
        assert!(file.to_string_lossy().contains("libc.so"));
    }

    #[cfg_attr(
        miri,
        ignore = "calls the dynamic loader and reads /proc/self/maps, which Miri cannot run"
    )]
    #[test]
    fn the_file_a_library_is_mapped_from_is_absolute_and_real() {
        let libc = mapped(&L, c"libc.so.6").expect("libc is mapped");
        let f = sym(&L, Scope::In(libc), c"gnu_get_libc_version").expect("glibc exports it");
        let file = super::mapped_file_at(&L, f).expect("libc is mapped from a file");
        assert!(file.is_absolute());
        assert_eq!(std::fs::canonicalize(&file).ok(), Some(file));
        assert_eq!(
            super::mapped_file_at(&L, core::ptr::NonNull::dangling()),
            None
        );
    }

    #[cfg_attr(
        miri,
        ignore = "calls the dynamic loader (dlopen, dladdr1), which Miri cannot run"
    )]
    #[test]
    fn a_definition_is_no_plt_stub() {
        let libc = mapped(&L, c"libc.so.6").expect("libc is mapped");
        let f = sym(&L, Scope::In(libc), c"gnu_get_libc_version").expect("glibc exports it");
        assert!(!super::undefined_at(&L, f));
    }
}
