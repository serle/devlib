//! Timelines and binary semaphores on every device: a timeline read, signalled from the host
//! and waited for, with a wait past its deadline answering `None`; exported and imported back
//! as one counter where the device offers it; and refused `NotExportable` where it does not
//! (llvmpipe offers a timeline no export).

mod common;

use core::time::Duration;

use devlib_vulkan::{Binary, BinaryHandle, BinarySpec, Refusal, Semaphore, Timeline, TimelineSpec};
use worldports::{Clock, World};
use worldports_host::Host;

#[test]
fn a_timeline_is_read_signalled_waited_for_and_shared_where_offered() {
    let Some(instance) = common::instance() else {
        return;
    };
    for device in common::devices(&instance) {
        let name = common::name(&device).to_owned();
        let offered = device.physical().facts().semaphore_exports;
        let timeline = Semaphore::<_, Timeline>::new(
            &device,
            TimelineSpec {
                initial: 3,
                exportable: false,
            },
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(timeline.value(), Ok(3));
        let soon = Host.clock().now() + Duration::from_millis(20);
        assert_eq!(
            timeline.wait_by(4, soon),
            Ok(None),
            "{name}: not yet signalled"
        );
        // SAFETY: 4 is above the counter, and nothing else signals it.
        unsafe { timeline.signal(4) }.expect("signal");
        let later = Host.clock().now() + Duration::from_secs(1);
        assert_eq!(timeline.wait_by(4, later), Ok(Some(())));
        assert_eq!(
            timeline.wait_by(2, later),
            Ok(Some(())),
            "an older value is passed"
        );
        assert_eq!(timeline.value(), Ok(4));

        let shared = Semaphore::<_, Timeline>::new(
            &device,
            TimelineSpec {
                initial: 0,
                exportable: true,
            },
        );
        if !offered.timeline_opaque_fd {
            assert_eq!(
                shared.expect_err("not offered").error(),
                &Refusal::NotExportable
            );
            println!("semaphores: {name} offers no timeline export");
            continue;
        }
        let shared = shared.unwrap_or_else(|e| panic!("{name}: {e}"));
        let fd = shared.export_opaque_fd().expect("export");
        // SAFETY: the descriptor is this device's own timeline export.
        let other = unsafe { Semaphore::import_opaque_fd(&device, fd) }.expect("import");
        // SAFETY: 9 is above both counters, which are one, and nothing else signals it.
        unsafe { other.signal(9) }.expect("signal through the import");
        assert_eq!(shared.value(), Ok(9), "{name}: one counter");
        assert_eq!(
            timeline
                .export_opaque_fd()
                .expect_err("made unexportable")
                .error(),
            &Refusal::NotExportable
        );
        println!("semaphores: {name} shared a timeline both ways");
    }
}

#[test]
fn a_binary_semaphore_is_made_and_destroyed_and_its_last_count_says_so() {
    let Some(instance) = common::instance() else {
        return;
    };
    for device in common::devices(&instance) {
        let binary = Semaphore::<_, Binary>::new(
            &device,
            BinarySpec {
                exportable: true,
                only: Some(BinaryHandle::SyncFile),
            },
        )
        .unwrap_or_else(|e| panic!("{}: {e}", common::name(&device)));
        let held = binary.clone();
        assert_eq!(binary.counts(), 2);
        let binary = binary
            .destroy()
            .expect_err("a clone holds a count")
            .into_owner();
        drop(held);
        binary.destroy().expect("the last count");
    }
}
