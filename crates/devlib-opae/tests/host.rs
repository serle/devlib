//! The library on this host: it binds, or it is absent and the test says so and passes; it is
//! refused for nothing but its version. Its line of the status report is printed either way.

use devlib::LoadError;
use devlib::test_util::absent;
use devlib_opae::Opae;
use worldports_host::Host;

#[test]
fn the_library_binds_or_is_absent() {
    let status = devlib_opae::status(&Host);
    assert_eq!(status.floor(), None, "report only");
    let line = status.to_string();
    let first = line.lines().next().unwrap_or_default();
    assert!(first.ends_with("   report only"), "{line}");
    eprintln!("{status}");
    match Opae::open(&Host) {
        Err(e @ LoadError::NotOffered { symbol: None, .. }) => {
            absent(&format!("libopae-c.so.2 is not on this host ({e})"));
        }
        Ok(bound) => eprintln!("libopae-c.so.2: {} ({:?})", bound.version(), bound.origin()),
        Err(e) => panic!("libopae-c.so.2 is on this host but refused: {e}"),
    }
}
