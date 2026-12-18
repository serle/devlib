//! The library on this host: it binds, or it is absent and the test says so and passes; it is
//! refused for nothing but its version. Its line of the status report is printed either way.

use devlib::LoadError;
use devlib::test_util::absent;
use devlib_nvshmem::Nvshmem;
use worldports_host::Host;

#[test]
fn the_library_binds_or_is_absent() {
    let status = devlib_nvshmem::status(&Host);
    // devlib's own row is in the union whether or not the library is here, under the name the
    // floors' ledger gives it.
    let own: Vec<_> = status
        .rows()
        .iter()
        .filter(|r| r.consumer == "devlib")
        .map(|r| (r.capability, r.required.to_string()))
        .collect();
    assert_eq!(own, [("nvshmem:version", "2.11.0".to_owned())]);
    eprintln!("{status}");
    match Nvshmem::open(&Host) {
        Err(e @ LoadError::NotOffered { symbol: None, .. }) => {
            absent(&format!("libnvshmem_host.so is not on this host ({e})"));
        }
        Ok(bound) => eprintln!(
            "libnvshmem_host.so: {} ({:?})",
            bound.version(),
            bound.origin()
        ),
        Err(e) => panic!("libnvshmem_host.so is on this host but refused: {e}"),
    }
}
