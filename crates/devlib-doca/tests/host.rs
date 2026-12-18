//! The library on this host: it binds, or it is absent and the test says so and passes; it is
//! refused for nothing but its version. Its line of the status report is printed either way.

use devlib::LoadError;
use devlib::test_util::absent;
use devlib_doca::Doca;
use worldports_host::Host;

#[test]
fn the_library_binds_or_is_absent() {
    let status = devlib_doca::status(&Host);
    eprintln!("{status}");
    match Doca::open(&Host) {
        Err(e @ LoadError::NotOffered { symbol: None, .. }) => {
            absent(&format!("libdoca_common.so is not on this host ({e})"));
        }
        Ok(bound) => eprintln!(
            "libdoca_common.so: {} ({:?})",
            bound.version(),
            bound.origin()
        ),
        Err(e) => panic!("libdoca_common.so is on this host but refused: {e}"),
    }
}
