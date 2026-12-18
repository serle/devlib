//! The crate builds alone: it depends on the core, worldports and `thiserror`, no other family
//! is in its graph, and it turns on no feature of the core. Asked of Cargo.

#[test]
fn the_crate_brings_no_other_family_and_turns_on_no_feature_of_the_core() {
    devlib::test_util::assert_builds_alone("devlib-wayland");
}
