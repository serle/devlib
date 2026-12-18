//! DOCA in a world that has it: a loader over tables of Rust functions stands for the four
//! packages, since this machine has none. The line is read from the common package and all
//! four bind; another line, a missing package, a missing version function and a missing entry
//! are each refused by name.

use core::ffi::{CStr, c_char, c_int, c_void};

use devlib::test_util::TableLoader;
use devlib::{LoadError, Version};
use devlib_doca::Doca;
use worldports::World;
use worldports_host::parts;

/// `const char* doca_version_runtime(void)`, of DOCA 3.6.
unsafe extern "C" fn line_3_6() -> *const c_char {
    c"3.6.0123".as_ptr()
}

/// Of DOCA 3.5: another line.
unsafe extern "C" fn line_3_5() -> *const c_char {
    c"3.5.1100".as_ptr()
}

// The three packages' witnesses: looked up, never called; each body its own, so each is an
// address of its own.
extern "C" fn gpu_create() -> c_int {
    1
}
extern "C" fn rxq_create() -> c_int {
    2
}
extern "C" fn flow_init() -> c_int {
    3
}
extern "C" fn flow_port_start() -> c_int {
    4
}

/// DOCA's flow entries, at no row: the line is the check.
#[devlib::table(library = Doca)]
struct Flow {
    doca_flow_init: unsafe extern "C" fn() -> c_int,
    doca_flow_port_start: unsafe extern "C" fn() -> c_int,
}

/// A world with DOCA's packages, `libdoca_common`'s line answered by `version` (none
/// exported when `None`); without `libdoca_flow.so` when `flow` is unset, and without its
/// `doca_flow_port_start` when `port` is.
fn world(
    version: Option<unsafe extern "C" fn() -> *const c_char>,
    flow: bool,
    port: bool,
) -> impl World {
    let package = |l: TableLoader, soname: &'static CStr, exports: &[(&CStr, *const c_void)]| {
        // SAFETY: each function has the signature DOCA's declaration and `Flow` give it.
        unsafe { l.library(soname, exports) }
    };
    let common: Vec<_> = version
        .map(|v| (c"doca_version_runtime", v as *const c_void))
        .into_iter()
        .collect();
    let mut l = package(TableLoader::new(), c"libdoca_common.so", &common);
    l = package(
        l,
        c"libdoca_gpunetio.so",
        &[(c"doca_gpu_create", gpu_create as *const c_void)],
    );
    l = package(
        l,
        c"libdoca_eth.so",
        &[(c"doca_eth_rxq_create", rxq_create as *const c_void)],
    );
    if flow {
        let mut exports = vec![(c"doca_flow_init", flow_init as *const c_void)];
        if port {
            exports.push((c"doca_flow_port_start", flow_port_start as *const c_void));
        }
        l = package(l, c"libdoca_flow.so", &exports);
    }
    parts! { loader: l }
}

#[test]
fn doca_reads_its_line_from_the_common_package_and_binds_all_four() {
    let w = world(Some(line_3_6), true, true);
    let doca = Doca::open(&w).expect("on DOCA's line");
    assert_eq!(doca.version(), Version::release("3.6.123"));
    let flow = Flow::resolve(&w).expect("both entries");
    // SAFETY: `flow_init` takes no argument.
    assert_eq!(unsafe { (flow.doca_flow_init)() }, 3);
    // SAFETY: `flow_port_start` takes no argument.
    assert_eq!(unsafe { (flow.doca_flow_port_start)() }, 4);
}

#[test]
fn doca_off_its_line_is_a_mismatch() {
    assert!(matches!(
        Doca::open(&world(Some(line_3_5), true, true)),
        Err(LoadError::Mismatch { library: "Doca", found, .. }) if found == Version::release("3.5.1100")
    ));
}

#[test]
fn doca_without_one_package_is_not_offered() {
    assert_eq!(
        Doca::open(&world(Some(line_3_6), false, true)).map(|_| ()),
        Err(LoadError::NotOffered {
            library: "Doca",
            symbol: None
        })
    );
}

/// With no row linked, an absent version function names it.
#[test]
fn doca_without_its_version_function_names_it() {
    assert_eq!(
        Doca::open(&world(None, true, true)).map(|_| ()),
        Err(LoadError::NotOffered {
            library: "Doca",
            symbol: Some("doca_version_runtime")
        })
    );
}

#[test]
fn a_doca_table_missing_an_entry_names_it() {
    assert_eq!(
        Flow::resolve(&world(Some(line_3_6), true, false)).map(|_| ()),
        Err(LoadError::NotOffered {
            library: "Doca",
            symbol: Some("doca_flow_port_start")
        })
    );
}
