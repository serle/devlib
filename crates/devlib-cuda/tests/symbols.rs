//! Each row names one exact symbol: the getter, asked for the row's name at the row's own
//! version, answers the address the library exports under the entry's name. The driver maps an
//! old name to a newer function from some version on, so a version too high is as wrong as one
//! too low, and this is where a wrong `since` or `c_name` is caught.
//!
//! The test asks the driver itself, beside devlib. Nothing is called but the getter, which
//! works before the driver is started. Where the library is absent, it says so and passes.

use core::ffi::{CStr, c_char, c_int, c_void};
use std::ffi::CString;
use std::sync::OnceLock;

use devlib::{LoadError, Version};
use devlib_cuda::Cuda;
use worldports_host::Host;

/// `cuGetProcAddress_v2(name, out, version, flags, found)`.
type Getter =
    unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int, u64, *mut c_int) -> c_int;

/// The driver's library, opened once more: the same object devlib bound.
struct Driver {
    library: *mut c_void,
    getter: Getter,
}

impl Driver {
    #[expect(
        clippy::disallowed_methods,
        reason = "the test asks the driver itself, beside devlib"
    )]
    fn open() -> Self {
        // SAFETY: the name is a C string; the library is already loaded, so this only counts.
        let library = unsafe { libc::dlopen(c"libcuda.so.1".as_ptr(), libc::RTLD_NOW) };
        assert!(!library.is_null(), "devlib bound it, so it opens");
        // SAFETY: the handle is live and the name is a C string.
        let getter = unsafe { libc::dlsym(library, c"cuGetProcAddress_v2".as_ptr()) };
        assert!(!getter.is_null(), "the getter is exported");
        // SAFETY: the address is the getter's, whose signature this is.
        let getter = unsafe { core::mem::transmute::<*mut c_void, Getter>(getter) };
        Self { library, getter }
    }

    /// The address the library exports under `name`, or null.
    #[expect(
        clippy::disallowed_methods,
        reason = "the test asks the driver itself, beside devlib"
    )]
    fn exported(&self, name: &CStr) -> *mut c_void {
        // SAFETY: the handle is live and the name is a C string.
        unsafe { libc::dlsym(self.library, name.as_ptr()) }
    }

    /// What the getter answers for `name` at `version`, or null where it finds none.
    fn asked(&self, name: &CStr, version: u32) -> *mut c_void {
        let version = c_int::try_from(version).expect("a version fits an int");
        let (mut address, mut found): (*mut c_void, c_int) = (core::ptr::null_mut(), -1);
        let getter = self.getter;
        // SAFETY: the name is a C string and both out arguments are valid for their writes;
        // the getter is callable before the driver is started.
        let status = unsafe { getter(name.as_ptr(), &raw mut address, version, 0, &raw mut found) };
        if status == 0 && found == 0 {
            address
        } else {
            core::ptr::null_mut()
        }
    }
}

/// Says what a test skipped, and why.
#[expect(clippy::print_stderr, reason = "a test says what it skipped")]
fn absent(what: &str) {
    eprintln!("skipped: {what}");
}

/// The driver's version; `None`, said once, where this machine has no driver. Bound once for
/// both tests: a second thread that asks while the first binds is told "not yet".
fn driver_version() -> Option<u32> {
    static VERSION: OnceLock<Option<u32>> = OnceLock::new();
    *VERSION.get_or_init(|| match Cuda::open(&Host) {
        Ok(bound) => bound.version().as_number(),
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            absent("libcuda.so.1 is not installed");
            None
        }
        Err(other) => panic!("libcuda is installed and did not bind: {other}"),
    })
}

#[test]
fn every_row_is_answered_the_exact_symbol_at_its_own_version() {
    let Some(version) = driver_version() else {
        return;
    };
    let driver = Driver::open();
    assert_eq!(Cuda::CATALOGUE.len(), 111);
    assert_eq!(Cuda::CATALOGUE.len(), Cuda::ENTRIES.len());
    let mut checked = 0;
    for columns in Cuda::CATALOGUE {
        let since = columns
            .since
            .and_then(Version::as_number)
            .expect("every row of a getter that takes a version has a `since`");
        if since > version {
            // A row newer than this driver: nothing to compare.
            continue;
        }
        let exact = driver.exported(&CString::new(columns.name).expect("a C name"));
        assert!(
            !exact.is_null(),
            "{} is exported by a driver at {version}",
            columns.name
        );
        let asked = driver.asked(&CString::new(columns.symbol).expect("a C name"), since);
        assert_eq!(
            asked, exact,
            "`{}` asked for at {since} is not the symbol {}",
            columns.symbol, columns.name
        );
        // The row asks at the first version that knows the name as this symbol.
        if let Some(before) = earlier(since) {
            let earlier = driver.asked(&CString::new(columns.symbol).expect("a C name"), before);
            assert_ne!(
                earlier, exact,
                "{} is already answered at {before}: its `since` is too high",
                columns.name
            );
        }
        checked += 1;
    }
    assert!(
        checked >= 105,
        "a driver from 12.0 has all but the six rows of 12.4: {checked}"
    );
    let renamed = Cuda::CATALOGUE
        .iter()
        .filter(|columns| columns.symbol != columns.name)
        .count();
    assert_eq!(renamed, 31, "the rows the getter knows by another name");
}

/// The version just before `since` in the driver's numbering (12040 follows 12030, and 12000
/// follows 11080), or `None` for the first.
fn earlier(since: u32) -> Option<u32> {
    match since {
        0..=2000 => None,
        _ if since.is_multiple_of(1000) => Some(since - 1000 + 90),
        _ => Some(since - 10),
    }
}

#[test]
fn a_version_too_high_is_answered_another_function() {
    let Some(version) = driver_version() else {
        return;
    };
    if version < 12050 {
        return absent("the driver is older than the last change to `cuCtxCreate`");
    }
    let driver = Driver::open();
    let v2 = driver.exported(c"cuCtxCreate_v2");
    // The name means `_v2` from 3.2, `_v3` from 11.4 and `_v4` from 12.5.
    assert_eq!(driver.asked(c"cuCtxCreate", 3020), v2);
    assert_eq!(driver.asked(c"cuCtxCreate", 11030), v2);
    let v3 = driver.asked(c"cuCtxCreate", 11040);
    let v4 = driver.asked(c"cuCtxCreate", 12050);
    assert!(!v3.is_null() && !v4.is_null());
    assert_ne!(v3, v2, "a table resolved at 11.4 would call `_v3` as `_v2`");
    assert_ne!(v4, v3);
    assert_eq!(v3, driver.exported(c"cuCtxCreate_v3"));
    // The suffixed name is no name the getter knows.
    assert!(driver.asked(c"cuCtxCreate_v2", 3020).is_null());
}
