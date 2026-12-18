//! Each row names one exact symbol: every function, global and thread-local word of the
//! catalogue is exported under its own name by one of the four files the library is. This is
//! where a misspelt row, or one DPDK has made a header function, is caught.
//!
//! The test asks the library itself, beside devlib. Nothing of DPDK is called and the EAL is
//! never started. Where DPDK is absent, it says so and passes.

use core::ffi::{CStr, c_void};
use std::ffi::CString;

use devlib::LoadError;
use devlib_dpdk::Dpdk;
use worldports_host::Host;

/// The four files of ABI 26.
const FILES: [&CStr; 4] = [
    c"librte_eal.so.26",
    c"librte_ethdev.so.26",
    c"librte_mempool.so.26",
    c"librte_mbuf.so.26",
];

/// The library's files, opened once more: the same objects devlib bound.
struct Exported([*mut c_void; 4]);

impl Exported {
    #[expect(
        clippy::disallowed_methods,
        reason = "the test asks the library itself, beside devlib"
    )]
    fn open() -> Self {
        Self(FILES.map(|file| {
            // SAFETY: the name is a C string; the file is already loaded, so this only counts.
            let library = unsafe { libc::dlopen(file.as_ptr(), libc::RTLD_NOW) };
            assert!(!library.is_null(), "devlib bound {file:?}, so it opens");
            library
        }))
    }

    /// Whether one of the files, or what it needs, exports `name`.
    #[expect(
        clippy::disallowed_methods,
        reason = "the test asks the library itself, beside devlib"
    )]
    fn has(&self, name: &CStr) -> bool {
        self.0.iter().any(|library| {
            // SAFETY: the handle is live and the name is a C string.
            !unsafe { libc::dlsym(*library, name.as_ptr()) }.is_null()
        })
    }
}

/// Says what a test skipped, and why.
#[expect(clippy::print_stderr, reason = "a test says what it skipped")]
fn absent(what: &str) {
    eprintln!("skipped: {what}");
}

#[test]
fn every_row_is_exported_under_its_own_name() {
    match Dpdk::open(&Host) {
        Ok(_) => {}
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("DPDK's libraries of ABI 26 are not installed");
        }
        Err(other) => panic!("DPDK is installed and did not bind: {other}"),
    }
    let library = Exported::open();
    assert_eq!(
        Dpdk::CATALOGUE.len(),
        85,
        "81 functions, 2 globals, 2 thread-local words"
    );
    assert_eq!(Dpdk::CATALOGUE.len(), Dpdk::ENTRIES.len());
    let mut optional = 0;
    for columns in Dpdk::CATALOGUE {
        assert_eq!(
            columns.symbol, columns.name,
            "no row is asked for by another name"
        );
        assert!(
            columns.node.is_none() && columns.since.is_none(),
            "{}",
            columns.name
        );
        let exported = library.has(&CString::new(columns.symbol).expect("a C name"));
        if columns.optional {
            // An experimental entry: DPDK may remove it in any release.
            optional += 1;
            continue;
        }
        assert!(exported, "{} is exported by DPDK of ABI 26", columns.name);
    }
    assert_eq!(optional, 2, "the two experimental rows");
}
