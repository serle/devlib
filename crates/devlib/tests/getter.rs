//! A getter that takes a version is asked for each entry at the version that entry appeared in,
//! never at one version for the whole table: against a fixture getter whose answer depends on
//! the version asked.

use std::ffi::{c_int, c_void};

use devlib::__private::fixtures::{self as fx, harness};
use devlib::{LoadError, Version};
use worldports_host::Host;

/// `fxgpa_ctx` is `fxgpa_ctx_v1` below 200 and `fxgpa_ctx_v2`, with an argument more, from 200;
/// `fxgpa_new` exists from 300. No one version gives this table both of its signatures.
#[devlib::table(library = fx::FxGetter, requires("fx:new" = Version::number(300)))]
struct Mixed {
    #[devlib(since = Version::number(100))]
    fxgpa_ctx: unsafe extern "C" fn() -> c_int,
    #[devlib(since = Version::number(300))]
    fxgpa_new: unsafe extern "C" fn() -> c_int,
}

#[test]
fn each_entry_is_asked_for_at_its_own_version() {
    let t = Mixed::resolve_by(&Host, harness::soon(&Host)).expect("both entries");
    // SAFETY: asked for at 100, `fxgpa_ctx` is `int fxgpa_ctx_v1(void)`.
    let ctx = unsafe { (t.fxgpa_ctx)() };
    assert_eq!(
        ctx, 1,
        "the form of 100, though the table's row, and its other entry, are of 300"
    );
    // SAFETY: `fxgpa_new` is `int fxgpa_new_v1(void)`.
    assert_eq!(unsafe { (t.fxgpa_new)() }, 300);
}

/// The process's entry, and the bound table a device's is read through.
#[devlib::table(library = fx::getter::FxGetter, requires("fx:ctx" = Version::number(100)))]
struct Process {
    fxgpa_ctx: _,
}

/// An entry the device's getter has, and an optional one it lacks.
#[devlib::table(library = fx::getter::FxGetter, per_handle(handle = *mut c_void))]
struct OfDevice {
    fxgpa_dev: _,
    fxgpa_dev_nope: Option<_>,
}

/// An entry the device's getter answers null for, required.
#[devlib::table(library = fx::getter::FxGetter, per_handle(handle = *mut c_void))]
struct Lacking {
    fxgpa_dev_nope: _,
}

#[test]
fn a_table_of_a_handle_is_asked_of_the_device_getter() {
    let process = Process::resolve_by(&Host, harness::soon(&Host)).expect("the getter's entry");
    // SAFETY: `fxgpa_ctx` at 100 is `int fxgpa_ctx_v1(void)`.
    assert_eq!(unsafe { process.fxgpa_ctx() }, 1);
    let mut token = 0_u8;
    let device: *mut c_void = (&raw mut token).cast();
    // SAFETY: the fixture's device getter only compares the device with null.
    let table = unsafe { process.resolve_for::<OfDevice>(device) }.expect("the device's entry");
    // SAFETY: `fxgpa_dev` is `int fxgpa_dev_entry(void)`.
    assert_eq!(unsafe { table.fxgpa_dev() }, 42);
    assert!(table.offered::<fx::getter::fxgpa_dev_nope>().is_none());
    // SAFETY: as above.
    let refused = unsafe { process.resolve_for::<Lacking>(device) };
    let missing = LoadError::NotOffered {
        library: "FxGetter",
        symbol: Some("fxgpa_dev_nope"),
    };
    assert_eq!(refused.err(), Some(missing));
}
