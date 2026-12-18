//! A bdev removed under an open descriptor, handled as the crate's docs say: the event
//! callback notes the removal in a cell, and the loop that polls drops the channel and then
//! the descriptor. Until then the removal waits; after it the name is gone.
//!
//! On memory: a malloc bdev, no target and no device. The subsystems start once per process,
//! so this file is one test. Where SPDK is absent, the test says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::cell::Cell;
use core::ffi::c_void;

use common::stage::{self, Told, poll_until, told};
use common::{spdk, start_env};
use devlib_spdk::abi;
use devlib_spdk::{BdevDesc, BdevDescSpec, IoChannel, IoChannelSpec};
use worldports_host::Host;

const MADE: &str = r#"{ "subsystems": [ { "subsystem": "bdev", "config": [
  { "method": "bdev_malloc_create", "params": { "name": "Malloc0", "num_blocks": 4096, "block_size": 512 } } ] } ] }"#;
const DELETED: &str = r#"{ "subsystems": [ { "subsystem": "bdev", "config": [
  { "method": "bdev_malloc_delete", "params": { "name": "Malloc0" } } ] } ] }"#;

/// What the event callback saw: how many removals, and how many other events.
#[derive(Default)]
struct Events {
    removed: Cell<u32>,
    other: Cell<u32>,
}

/// Notes the event, and does nothing else: the owners are not reachable from here.
unsafe extern "C" fn noted(
    kind: abi::spdk_bdev_event_type,
    _: *mut abi::spdk_bdev,
    ctx: *mut c_void,
) {
    // SAFETY: `ctx` is the `Events` the descriptor was opened with, which outlives it.
    let events = unsafe { &*ctx.cast::<Events>() };
    let count = if kind == abi::spdk_bdev_event_type::REMOVE {
        &events.removed
    } else {
        &events.other
    };
    count.set(count.get() + 1);
}

#[test]
fn a_removal_waits_for_the_owners_and_the_poll_loop_drops_them() {
    let Some(s) = spdk(&Host) else { return };
    let _env = start_env(&s, c"devlib-removal");
    let thread = stage::up(&s);
    // SAFETY: no configuration is being loaded.
    unsafe { s.spdk_rpc_set_state(abi::SPDK_RPC_RUNTIME) };
    assert_eq!(stage::load(&s, thread, MADE), 0, "the malloc bdev");

    let events = Events::default();
    let spec = BdevDescSpec {
        name: c"Malloc0",
        write: true,
        event: noted,
        ctx: core::ptr::from_ref(&events).cast_mut().cast(),
    };
    // SAFETY: the subsystems are started and the thread stays current; `events` outlives
    // the descriptor.
    let desc = unsafe { BdevDesc::new(&s, spec) }.expect("the bdev opens");
    // SAFETY: the thread that opened is current; no request is submitted.
    let ch = unsafe { IoChannel::new(&s, IoChannelSpec { desc: &desc }) }.expect("a channel");

    // The removal is asked for. Its answer waits for the descriptor.
    let answer = Told::default();
    let mut text = DELETED.as_bytes().to_vec();
    let size = isize::try_from(text.len()).expect("a short text");
    // SAFETY: the bytes are valid for the call, which copies them; `told` writes `answer`,
    // which outlives the wait below; the application's thread is current.
    unsafe {
        s.spdk_subsystem_load_config(text.as_mut_ptr().cast(), size, told, answer.arg(), true);
    }
    poll_until(&s, thread, "the removal's event", || {
        events.removed.get() > 0
    });
    stage::settle(&s, thread);
    assert_eq!(
        (events.removed.get(), events.other.get(), answer.0.get()),
        (1, 0, None),
        "told once, and the removal waits while the descriptor is open"
    );

    // What the loop that polls does when it sees the note: the channel, then the descriptor.
    drop(ch);
    drop(desc);
    poll_until(&s, thread, "the removal's answer", || {
        answer.0.get().is_some()
    });
    assert_eq!(answer.0.get(), Some(0), "the bdev is removed");
    // SAFETY: as the first open.
    let again = unsafe { BdevDesc::new(&s, spec) };
    let refused = again.expect_err("the name is gone");
    assert_eq!(refused.error().raw_os_error(), Some(19), "ENODEV");
    stage::down(&s, thread);
    eprintln!(
        "removal: 1 event; the delete waited while the descriptor was open and answered 0 \
         after the channel and the descriptor were dropped; the name then opens as ENODEV"
    );
}
