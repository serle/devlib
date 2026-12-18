//! The crate builds beside devlib-ibverbs only: it depends on the core, worldports, `thiserror`
//! and the doorbell, and on the family whose queue pairs it drives. Asked of Cargo.

#[test]
fn the_crate_brings_verbs_and_no_other_family() {
    devlib::test_util::assert_builds_beside(
        "devlib-mlx5dv",
        &["devlib-ibverbs", "devlib-doorbell"],
    );
}
