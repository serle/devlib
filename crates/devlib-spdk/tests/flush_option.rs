//! When the NVMe bdev module's `enable_flush` option takes: in the start-up configuration it
//! does, and loaded in the run-time state the same method is skipped while the load answers 0.
//! The option is read back from the module itself, so the test sees the effect and not the
//! request. No bdev is made and no device is touched.
//!
//! The subsystems start once per process, so this file is one test. Where SPDK is absent, the
//! test says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use common::stage;
use common::{spdk, start_env};
use devlib_spdk::abi;
use worldports_host::Host;

/// The method that would turn the option off again, as a configuration of its own.
const OFF: &str = r#"{ "subsystems": [ { "subsystem": "bdev", "config": [
  { "method": "bdev_nvme_set_options", "params": { "enable_flush": false } } ] } ] }"#;

#[test]
fn the_flush_option_takes_in_the_start_up_state_and_is_skipped_at_run_time() {
    let Some(s) = spdk(&Host) else { return };
    let _env = start_env(&s, c"devlib-flush-option");
    assert!(!stage::sends_flushes(), "off by default");
    let thread = stage::up_with(&s, stage::SEND_FLUSHES);
    assert!(
        stage::sends_flushes(),
        "set by the start-up configuration, read back from the module"
    );
    // SAFETY: no configuration is being loaded.
    unsafe { s.spdk_rpc_set_state(abi::SPDK_RPC_RUNTIME) };
    let answer = stage::load(&s, thread, OFF);
    assert_eq!(answer, 0, "the load answers 0");
    assert!(
        stage::sends_flushes(),
        "and the method was skipped: registered for both states, it runs only at start-up"
    );
    stage::down(&s, thread);
    eprintln!(
        "flush option: off by default; on after the start-up configuration; a run-time load of \
         the same method answered {answer} and changed nothing"
    );
}
