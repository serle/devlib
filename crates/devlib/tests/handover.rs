//! The kept duplicate after a failed import whose driver closed the number it was given: the
//! number was placed high, so another thread's `dup` of the same file lands below it, and the
//! settle closes nothing of that thread's.

use std::os::fd::{AsFd, AsRawFd};

use devlib::handover::{RESERVE, Refused, give_up};
use worldports::{MemfdFlags, Os, RlimitResource, World};
use worldports_host::Host;

/// Whether `number` is an open descriptor of this process.
fn open(number: i32) -> bool {
    // SAFETY: a query of a number; it changes nothing.
    unsafe { libc::fcntl(number, libc::F_GETFD) >= 0 }
}

#[test]
#[cfg_attr(miri, ignore = "real descriptors")]
fn a_closed_number_is_not_one_another_threads_dup_can_take() {
    let os = Host.os();
    let file = os
        .memfd_create(c"handover", MemfdFlags::CLOEXEC)
        .expect("a memfd");
    let other = os
        .dup_cloexec(&file)
        .expect("the program's other descriptor of the file");
    let soft = os
        .getrlimit(RlimitResource::Nofile)
        .expect("the limit")
        .soft;
    let floor = i32::try_from(soft.unwrap_or(1 << 20).min(1 << 20)).expect("fits") - RESERVE;

    let given = give_up(&Host, file).map_err(|(_, e)| e).expect("given up");
    let number = given.number();
    assert!(number >= floor, "{number} is placed at or above {floor}");
    assert!(open(number));

    // The driver fails and closes the number (as the A1000 does); meanwhile another thread
    // duplicates its own descriptor of the same file, and gets the lowest free number.
    // SAFETY: the number is the import's, which "closes" it here.
    assert_eq!(unsafe { libc::close(number) }, 0);
    let raw = other.as_fd().as_raw_fd();
    // SAFETY: a duplicate of a descriptor this test holds; closed below.
    let theirs = std::thread::spawn(move || unsafe { libc::dup(raw) })
        .join()
        .expect("the other thread");
    assert!(theirs >= 0);
    assert_ne!(
        theirs, number,
        "an ordinary dup never lands at the placed number"
    );

    // SAFETY: the number was handed to one "import", which failed.
    let keep = unsafe { given.settle_failed(&Host) };
    assert!(open(theirs), "the other thread's descriptor was not closed");
    assert!(
        open(keep.as_fd().as_raw_fd()),
        "the kept duplicate is the caller's"
    );
    // SAFETY: the other thread's duplicate, closed once.
    unsafe { libc::close(theirs) };
    println!("handover: placed at {number} (floor {floor}); another dup took {theirs}");
}

/// A table full below the floor: an ordinary descriptor would land in the reserve, so the
/// give-up is refused, with the descriptor back. Run alone: it lowers the process's limit.
#[test]
#[cfg_attr(miri, ignore = "real descriptors")]
fn a_full_table_below_the_floor_is_refused() {
    if !devlib::test_util::alone("a_full_table_below_the_floor_is_refused") {
        return;
    }
    let limit = libc::rlimit {
        rlim_cur: 400,
        rlim_max: 400,
    };
    // SAFETY: a valid limit for this process alone (re-run by itself).
    let set = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit) };
    assert_eq!(set, 0);
    let floor = 400 - RESERVE;
    let os = Host.os();
    let file = os
        .memfd_create(c"handover", MemfdFlags::CLOEXEC)
        .expect("a memfd");
    // Fill the table up to the floor: the next plain dup lands at or above it.
    let mut fillers = Vec::new();
    loop {
        let filler = os.dup_cloexec(&file).expect("a filler");
        let at = filler.as_fd().as_raw_fd();
        fillers.push(filler);
        if at >= floor - 1 {
            break;
        }
    }
    let (back, why) = give_up(&Host, file).expect_err("the table below the floor is full");
    assert!(matches!(why, Refused::Reserve), "{why}");
    assert!(
        open(back.as_fd().as_raw_fd()),
        "the descriptor came back open"
    );
    // With room below the floor again, it is given up.
    fillers.truncate(fillers.len() - 8);
    let given = give_up(&Host, back).map_err(|(_, e)| e).expect("given up");
    assert!(given.number() >= floor);
    // SAFETY: the number was handed to no import: settled as a failure, it is closed.
    drop(unsafe { given.settle_failed(&Host) });
    println!("handover: a full table below {floor} refused the reserve");
}
