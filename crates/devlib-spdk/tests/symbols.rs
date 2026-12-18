//! Each row names one exact symbol: every function of the catalogue is exported under its own
//! name by the file its row names, the env layer's or the NVMe driver's. This is where a
//! misspelt row, or one SPDK has made a header function, is caught.
//!
//! The test asks the library itself, beside devlib. Nothing of SPDK is called and the env
//! layer is never started. Where SPDK is absent, it says so and passes.

use core::ffi::{CStr, c_void};
use std::ffi::CString;

use devlib::LoadError;
use devlib::test_util::absent;
use devlib_spdk::Spdk;
use worldports_host::Host;

/// One of the library's files, asked again: the same object devlib bound.
#[expect(
    clippy::disallowed_methods,
    reason = "the test asks the library itself, beside devlib"
)]
fn reopened(file: &CStr) -> *mut c_void {
    // SAFETY: the name is a C string; the file is already loaded, so this loads nothing.
    let library = unsafe { libc::dlopen(file.as_ptr(), libc::RTLD_NOW | libc::RTLD_NOLOAD) };
    assert!(!library.is_null(), "devlib bound {file:?}, so it is there");
    library
}

/// Where `library` and what it records offer `name`, and the file that address lies in.
#[expect(
    clippy::disallowed_methods,
    reason = "the test asks the library itself, beside devlib"
)]
fn exported_by(library: *mut c_void, name: &CStr) -> Option<String> {
    // SAFETY: the handle is live and the name is a C string.
    let at = unsafe { libc::dlsym(library, name.as_ptr()) };
    if at.is_null() {
        return None;
    }
    let mut info: libc::Dl_info = unsafe {
        // SAFETY: a C structure of pointers, which zeros fill.
        core::mem::zeroed()
    };
    // SAFETY: `at` is an address in a loaded object and `info` is valid for the write.
    assert_ne!(unsafe { libc::dladdr(at, &raw mut info) }, 0);
    // SAFETY: the loader's name of the object, a C string that lives as long as it does.
    let file = unsafe { CStr::from_ptr(info.dli_fname) };
    Some(file.to_string_lossy().into_owned())
}

#[test]
fn every_row_is_exported_under_its_own_name_by_the_file_it_names() {
    match Spdk::open(&Host) {
        Ok(_) => {}
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("SPDK 26.01 is not installed, or a file of its set is not");
        }
        Err(other) => panic!("SPDK is installed and did not bind: {other}"),
    }
    assert_eq!(Spdk::CATALOGUE.len(), 95, "95 functions");
    assert_eq!(Spdk::CATALOGUE.len(), Spdk::ENTRIES.len());
    // Each file the family binds, with the rows it exports: what each row's `from:` says,
    // told here by the row's name.
    let files = [
        (c"libspdk_env_dpdk.so.16.1", 13),
        (c"libspdk_nvme.so.17.0", 42),
        (c"libspdk_thread.so.12.0", 11),
        (c"libspdk_init.so.7.0", 3),
        (c"libspdk_rpc.so.8.0", 1),
        (c"libspdk_bdev.so.19.0", 15),
        (c"libspdk_dma.so.6.0", 10),
    ];
    let file_of = |name: &str| -> usize {
        let threads = ["spdk_set_thread", "spdk_get_thread", "spdk_put_io_channel"];
        if name.starts_with("spdk_nvme_") {
            1
        } else if name.starts_with("spdk_thread_") || threads.contains(&name) {
            2
        } else if name.starts_with("spdk_subsystem_") {
            3
        } else if name.starts_with("spdk_rpc_") {
            4
        } else if name.starts_with("spdk_bdev_") {
            5
        } else if name.starts_with("spdk_memory_domain_") {
            6
        } else {
            0
        }
    };
    let opened = files.map(|(file, _)| reopened(file));
    let mut rows = [0; 7];
    for columns in Spdk::CATALOGUE {
        assert_eq!(
            columns.symbol, columns.name,
            "no row is asked for by another name"
        );
        assert!(
            columns.node.is_none() && columns.since.is_none() && !columns.optional,
            "{}: SPDK versions no symbol, and no row is optional",
            columns.name
        );
        let name = CString::new(columns.symbol).expect("a C name");
        let at = file_of(columns.name);
        rows[at] += 1;
        let file = files[at].0.to_str().expect("a file's name");
        let found = exported_by(opened[at], &name)
            .unwrap_or_else(|| panic!("{} is exported by SPDK 26.01", columns.name));
        assert!(
            found.contains(file.trim_end_matches(|c: char| c == '.' || c.is_ascii_digit())),
            "{} is exported by {found}, not by {file}",
            columns.name
        );
    }
    assert_eq!(rows, files.map(|(_, rows)| rows));
}
