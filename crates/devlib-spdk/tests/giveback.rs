//! The real-drive script's give-back, run against a made-up machine: `tests/drive_giveback.sh`
//! puts a folder in place of `/sys` and `/proc` and harmless commands in place of the rig, and
//! interrupts `tests/drive.sh` where a drive would be lost. No drive is touched and no test of
//! the hardware lane is started.

use std::process::Command;

#[test]
fn the_drive_script_gives_the_drive_back_whatever_interrupts_it() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/drive_giveback.sh");
    let ran = Command::new("sh")
        .arg(script)
        .output()
        .expect("a shell runs the script");
    let (said, why) = (
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr),
    );
    assert!(ran.status.success(), "{said}{why}");
    eprint!("{said}");
}
