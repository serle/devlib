//! Counted owners hold their parents: memory and a semaphore keep their device alive past the
//! last handle the caller dropped, and the device its instance; `destroy`/`free` end only the
//! last count, and give the owner back while a clone holds one.

mod common;

use devlib_vulkan::{Exports, Memory, MemorySpec, NotEnded, Semaphore, Timeline, TimelineSpec};

#[test]
fn children_hold_their_parents_and_only_the_last_count_ends() {
    let Some(instance) = common::instance() else {
        return;
    };
    let mut devices = common::devices(&instance);
    let Some(device) = devices.pop() else { return };
    drop(devices);
    assert!(instance.counts() > 1, "the device holds its instance");
    let device_counts = device.counts();
    let spec = MemorySpec {
        size: 4096,
        memory_type: 0,
        exports: Exports::empty(),
        mapped: false,
    };
    let memory = Memory::new(&device, spec).expect("memory");
    let timeline =
        Semaphore::<_, Timeline>::new(&device, TimelineSpec::default()).expect("a timeline");
    assert_eq!(
        device.counts(),
        device_counts + 2,
        "each child holds a count of its device"
    );

    let device = device.destroy().expect_err("its children hold it");
    assert_eq!(device.error(), &NotEnded::Shared);
    let device = device.into_owner();
    let instance = instance
        .destroy()
        .expect_err("the device holds it")
        .into_owner();
    drop(device);

    // The children still work: their device and instance are alive through them.
    assert_eq!(timeline.value(), Ok(0));
    let copy = memory.clone();
    let memory = memory.free().expect_err("a clone holds it").into_owner();
    drop(copy);
    memory.free().expect("the last count");
    timeline
        .destroy()
        .expect("the last count, and with it the device's");
    assert_eq!(instance.counts(), 1, "nothing holds the instance now");
    instance.destroy().expect("the last count");
}
