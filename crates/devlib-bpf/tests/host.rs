//! libbpf on this host: it binds at the ABI's release or later, its release read through the
//! two functions agrees with the string the library gives, devlib's own row sets the floor,
//! and a consumer's table resolves. Where the library is absent, it says so and passes.

use core::ffi::{CStr, c_char, c_int, c_uint, c_void};

use devlib::test_util::absent;
use devlib::{LoadError, Version};
use devlib_bpf::{Bpf, attached, codes};
use worldports_host::Host;

/// A libbpf consumer's table.
#[devlib::table(library = Bpf)]
struct Calls {
    #[devlib(node = "LIBBPF_0.7.0")]
    bpf_xdp_attach: unsafe extern "C" fn(c_int, c_int, c_uint, *const c_void) -> c_int,
    #[devlib(node = "LIBBPF_0.6.0")]
    libbpf_version_string: unsafe extern "C" fn() -> *const c_char,
}

#[test]
fn libbpf_reads_its_release_through_two_functions() {
    // devlib's own row is in the union whether or not the library is here, under the name the
    // library's own file gives it.
    let status = devlib_bpf::status(&Host);
    let own: Vec<_> = status
        .rows()
        .iter()
        .filter(|r| r.consumer == "devlib")
        .map(|r| (r.capability, r.required.to_string()))
        .collect();
    assert_eq!(own, [("bpf:abi", "1.0".to_owned())]);
    eprintln!("{status}");

    let bpf = match Bpf::open(&Host) {
        Err(e @ LoadError::NotOffered { symbol: None, .. }) => {
            absent(&format!("libbpf.so.1 is not on this host ({e})"));
            return;
        }
        other => other.expect("libbpf 1.0 or later binds"),
    };
    assert!(
        bpf.version() >= Version::release("1.0"),
        "{}",
        bpf.version()
    );
    assert_eq!(bpf.floor().map(|r| r.capability), Some("bpf:abi"));
    assert!(
        status
            .to_string()
            .contains("\n  devlib    bpf:abi                1.0     \u{25c4} sets the floor"),
        "{status}"
    );
    let calls = Calls::resolve(&Host).expect("both entries");
    // SAFETY: it takes nothing.
    let text = unsafe { (calls.libbpf_version_string)() };
    // SAFETY: a NUL-terminated static string, "v1.6".
    let text = unsafe { CStr::from_ptr(text) };
    assert_eq!(
        text.to_str().ok().and_then(|t| t.strip_prefix('v')),
        Some(bpf.version().to_string().as_str()),
        "the two functions agree with the string"
    );
    let _ = calls.bpf_xdp_attach;
    eprintln!("libbpf: {}", bpf.version());
}

#[test]
fn an_interface_that_is_not_there_is_refused_by_name_and_interface_0_as_out_of_range() {
    #[devlib::table(library = devlib_bpf::Bpf)]
    struct Query {
        bpf_xdp_query: _,
    }
    let calls = match Query::resolve(&Host) {
        Err(e @ LoadError::NotOffered { symbol: None, .. }) => {
            absent(&format!("libbpf.so.1 is not on this host ({e})"));
            return;
        }
        other => other.expect("the entry"),
    };
    let code = |index| attached(&calls, index).map_err(|e| e.error().raw_os_error());
    assert_eq!(code(0x7fff_fff0).err(), Some(Some(codes::ENODEV.get())));
    assert_eq!(code(0).err(), Some(Some(codes::ERANGE.get())));
    assert!(code(1).is_ok(), "the loopback");
}
