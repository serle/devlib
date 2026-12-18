//! The crate builds beside devlib-dpdk only: it depends on the core, worldports, `thiserror` and
//! devlib-dpdk (whose EAL the env layer can run over), no other family is in its graph, and it
//! turns on no feature of the core. Asked of Cargo.

use devlib::test_util::assert_builds_beside;

#[test]
fn the_crate_brings_no_family_but_dpdk_and_turns_on_no_feature_of_the_core() {
    assert_builds_beside("devlib-spdk", &["devlib-dpdk"]);
}
