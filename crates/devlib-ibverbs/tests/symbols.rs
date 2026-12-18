//! Each row names one exact symbol: the library exports the row's name at the row's node, and
//! that node is the name's default version, the one a C program linked today is given. This
//! is where a wrong `node` is caught.
//!
//! The test asks the library itself, beside devlib. Nothing of the library is called. Where
//! the library is absent, it says so and passes.

use core::ffi::{CStr, c_void};
use std::ffi::CString;

use devlib::LoadError;
use devlib_ibverbs::Ibverbs;
use worldports_host::Host;

/// The library, opened once more: the same object devlib bound.
struct Exported(*mut c_void);

impl Exported {
    #[expect(
        clippy::disallowed_methods,
        reason = "the test asks the library itself, beside devlib"
    )]
    fn open() -> Self {
        // SAFETY: the name is a C string; the library is already loaded, so this only counts.
        let library = unsafe { libc::dlopen(c"libibverbs.so.1".as_ptr(), libc::RTLD_NOW) };
        assert!(!library.is_null(), "devlib bound it, so it opens");
        Self(library)
    }

    /// The address of the default version of `name`, or null.
    #[expect(
        clippy::disallowed_methods,
        reason = "the test asks the library itself, beside devlib"
    )]
    fn default(&self, name: &CStr) -> *mut c_void {
        // SAFETY: the handle is live and the name is a C string.
        unsafe { libc::dlsym(self.0, name.as_ptr()) }
    }

    /// The address of `name` at `node`, or null.
    #[expect(
        clippy::disallowed_methods,
        reason = "the test asks the library itself, beside devlib"
    )]
    fn at(&self, name: &CStr, node: &CStr) -> *mut c_void {
        // SAFETY: the handle is live and both names are C strings.
        unsafe { libc::dlvsym(self.0, name.as_ptr(), node.as_ptr()) }
    }
}

/// Says what a test skipped, and why.
#[expect(clippy::print_stderr, reason = "a test says what it skipped")]
fn absent(what: &str) {
    eprintln!("skipped: {what}");
}

#[test]
fn every_row_is_exported_at_its_node_and_that_node_is_the_default() {
    match Ibverbs::open(&Host) {
        Ok(_) => {}
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libibverbs.so.1 is not installed");
        }
        Err(other) => panic!("libibverbs is installed and did not bind: {other}"),
    }
    let library = Exported::open();
    assert_eq!(Ibverbs::CATALOGUE.len(), 54, "39 functions and 15 slots");
    assert_eq!(Ibverbs::CATALOGUE.len(), Ibverbs::ENTRIES.len());
    let mut checked = 0;
    let mut slots = 0;
    for columns in Ibverbs::CATALOGUE {
        // A slot is a field of a structure: the library exports no such name.
        if columns.slot {
            assert_eq!(columns.node, None, "{}: no name finds a slot", columns.name);
            slots += 1;
            continue;
        }
        let node = columns
            .node
            .expect("every row of a library that versions its symbols has a `node`");
        assert_eq!(
            columns.symbol, columns.name,
            "no row is asked for by another name"
        );
        let name = CString::new(columns.symbol).expect("a C name");
        let exact = library.at(&name, &CString::new(node).expect("a C name"));
        if exact.is_null() {
            // A row newer than this library: nothing to compare.
            assert!(
                !matches!(node, "IBVERBS_1.0" | "IBVERBS_1.1"),
                "{} is exported by every library",
                columns.name
            );
            continue;
        }
        assert_eq!(
            library.default(&name),
            exact,
            "{node} is not the default version of {}",
            columns.name
        );
        checked += 1;
    }
    assert_eq!(slots, 15);
    assert!(
        checked >= 31,
        "a library from IBVERBS_1.1 has all but the eight rows of later nodes: {checked}"
    );
}
