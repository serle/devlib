//! A booked part through the door in the posting seam's order (worldports' `Booked`): marked
//! posted once the table holds it, unmarked when the library refuses it, and handed back posted,
//! once, on the device's word. Run natively and under Miri.

use devlib::lease::{Door, Leases, SubmitError};
use worldports::conformance::Booking;

/// The library's answer for a refused submit, `-EINVAL`.
const REFUSED: i32 = -22;

#[test]
fn a_booked_part_is_marked_at_the_post_unmarked_at_a_refusal_and_handed_back_once() {
    // SAFETY: no device is involved: the door only keeps the booking's marks.
    let (part, ledger) = unsafe { Booking::new(4096) };
    let door = Door::new(Leases::<Booking, 4, u32>::new());

    // Refused: the part comes back unposted, as the seam asks.
    let lease = door.lend_booked(part).expect("a slot");
    let refused = door.settle_booked(lease, REFUSED);
    let Err(SubmitError::Refused { code, lent: part }) = refused else {
        panic!("the library refused it");
    };
    assert_eq!(code, REFUSED);
    assert!(!part.is_posted(), "a refused part is unmarked");

    // Taken: posted until the device's word hands it back.
    let lease = door.lend_booked(part).expect("a slot");
    let key = door.key(&lease);
    door.settle_booked(lease, 0).expect("taken");
    let mut door = door;
    assert!(door.next().is_none(), "nothing has completed");
    assert!(door.arrive_key(key, 7), "the completion names the lease");
    let (part, status) = door.next().expect("completed");
    assert_eq!(status, 7);
    assert!(part.is_posted(), "posted until it is handed back");
    part.hand_back();
    assert_eq!(ledger.handed_back(), 1);
    assert!(door.next().is_none(), "handed back once");
    assert!(door.end(|| (), |_, _| unreachable!("nothing is out")));
}

/// A part the table cannot hold is never marked.
#[test]
fn a_full_table_hands_the_part_back_unmarked() {
    // SAFETY: no device is involved: the door only keeps the bookings' marks.
    let (first, ledger) = unsafe { Booking::new(64) };
    // SAFETY: as above.
    let second = unsafe { Booking::on(&ledger, 64) };
    let door = Door::new(Leases::<Booking, 1, u32>::new());
    let lease = door.lend_booked(first).expect("the one slot");
    let key = door.key(&lease);
    let Err(SubmitError::Full(second)) = door.lend_booked(second) else {
        panic!("one slot");
    };
    assert!(!second.is_posted());
    door.settle_booked(lease, 0).expect("taken");
    let mut door = door;
    assert!(door.arrive_key(key, 0));
    let (first, _) = door.next().expect("completed");
    first.hand_back();
    drop(second);
    assert_eq!(ledger.handed_back(), 1);
    assert!(door.end(|| (), |_, _| unreachable!("nothing is out")));
}
