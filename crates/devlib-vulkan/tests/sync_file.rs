//! A binary semaphore's sync file (behind `test_hw`), on every device that exports one: it
//! polls readable through the world once the work that signals it is done, imports back
//! temporarily into another binary semaphore, and a submission waiting on that one runs.

#![cfg(feature = "test_hw")]

mod common;
#[path = "common/gpu.rs"]
mod gpu;

use core::time::Duration;

use devlib_vulkan::{Binary, BinaryHandle, BinarySpec, Semaphore, Timeline, TimelineSpec};
use worldports::{Clock, World};
use worldports_host::Host;

#[test]
fn a_sync_file_polls_signalled_and_imports_back() {
    let Some(instance) = common::instance() else {
        return;
    };
    for device in common::devices(&instance) {
        let name = common::name(&device).to_owned();
        if !device.physical().facts().semaphore_exports.binary_sync_fd {
            continue;
        }
        let signalled = Semaphore::<_, Binary>::new(
            &device,
            BinarySpec {
                exportable: true,
                only: Some(BinaryHandle::SyncFile),
            },
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        let gate = Semaphore::<_, Binary>::new(&device, BinarySpec::default())
            .expect("a binary semaphore");
        let done =
            Semaphore::<_, Timeline>::new(&device, TimelineSpec::default()).expect("a timeline");
        let gpu = gpu::Gpu::new(device);
        let cmd = gpu.begin();
        gpu.submit(cmd, &[], &[(signalled.as_ptr(), 0)]);
        // SAFETY: its signal was submitted just now.
        let Some(file) = unsafe { signalled.export_sync_file() }.expect("an export") else {
            // The work finished first and the driver answered -1: nothing to wait for.
            println!("sync_file: {name} answered -1: already signalled");
            continue;
        };
        let os = Host.os();
        let deadline = Host.clock().now() + Duration::from_secs(5);
        assert_eq!(
            file.wait_by(os, deadline).expect("poll"),
            Some(()),
            "{name}: readable once done"
        );
        assert!(file.signalled(os).expect("poll"), "{name}");
        // SAFETY: nothing is pending on `gate`.
        unsafe { gate.import_sync_file(file) }.expect("imported back");
        let cmd = gpu.begin();
        gpu.submit(cmd, &[(gate.as_ptr(), 0)], &[(done.as_ptr(), 1)]);
        assert_eq!(
            done.wait_by(1, Host.clock().now() + Duration::from_secs(5)),
            Ok(Some(()))
        );
        println!("sync_file: {name} polled, imported back and waited on");
        drop(gpu);
    }
}
