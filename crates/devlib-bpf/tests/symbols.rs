//! Each row names one exact symbol: the library exports the row's name at the row's node, and
//! that node is the name's default version, the one a C program linked today is given. This
//! is where a wrong `node` is caught.
//!
//! The test asks the library itself, beside devlib. Nothing of the library is called. Where
//! the library is absent, it says so and passes.

use core::ffi::{CStr, c_void};
use std::ffi::CString;

use devlib::LoadError;
use devlib_bpf::Bpf;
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
        let library = unsafe { libc::dlopen(c"libbpf.so.1".as_ptr(), libc::RTLD_NOW) };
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
    match Bpf::open(&Host) {
        Ok(_) => {}
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libbpf.so.1 is not installed");
        }
        Err(other) => panic!("libbpf is installed and did not bind: {other}"),
    }
    let library = Exported::open();
    assert_eq!(Bpf::CATALOGUE.len(), 24, "24 functions");
    assert_eq!(Bpf::CATALOGUE.len(), Bpf::ENTRIES.len());
    for columns in Bpf::CATALOGUE {
        assert!(!columns.slot, "the family has no slot");
        let node = columns
            .node
            .expect("every row of a library that versions its symbols has a `node`");
        assert_eq!(
            columns.symbol, columns.name,
            "no row is asked for by another name"
        );
        let name = CString::new(columns.symbol).expect("a C name");
        let exact = library.at(&name, &CString::new(node).expect("a C name"));
        // The table's floor is 1.0, and no row is of a later node: all are there.
        assert!(!exact.is_null(), "{} at {node}", columns.name);
        assert_eq!(
            library.default(&name),
            exact,
            "{node} is not the default version of {}",
            columns.name
        );
    }
}
