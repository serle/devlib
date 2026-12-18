//! The completion queue over memory of the test's own: whose an entry is, what it says, the
//! place given back, and the word the queue is armed with.

use worldports_host::Host;

use super::{Arm, CqRing};
use crate::abi::{mlx5_cqe_opcode, mlx5_cqe_syndrome, mlx5_cqe64, mlx5dv_cq};

/// The memory a completion queue is made of, as a card leaves it: every entry invalid.
struct Queue {
    buf: Vec<mlx5_cqe64>,
    record: Vec<u32>,
    page: Vec<u64>,
}

impl Queue {
    fn new(entries: usize, taken: u32) -> Self {
        let invalid = || mlx5_cqe64 {
            op_own: 0xf0,
            ..mlx5_cqe64::default()
        };
        Self {
            buf: (0..entries).map(|_| invalid()).collect(),
            record: vec![taken.to_be(), 0],
            page: vec![0; 8],
        }
    }

    fn ring(&mut self) -> CqRing {
        let at = mlx5dv_cq {
            buf: self.buf.as_mut_ptr().cast(),
            dbrec: self.record.as_mut_ptr(),
            cqe_cnt: u32::try_from(self.buf.len()).unwrap(),
            cqe_size: 64,
            cq_uar: self.page.as_mut_ptr().cast(),
            cqn: 0x77,
            ..mlx5dv_cq::default()
        };
        // SAFETY: memory of this value's own, which outlives every test's use of the ring; its
        // length is a power of two; nothing else polls.
        unsafe { CqRing::new(&at) }.unwrap()
    }
}

/// An entry the card wrote, with the low bits of its last byte.
fn entry(opcode: mlx5_cqe_opcode, low: u8, counter: u16) -> mlx5_cqe64 {
    mlx5_cqe64 {
        op_own: u8::try_from(opcode.0 << 4).unwrap() | low,
        wqe_counter: counter.to_be(),
        sop_drop_qpn: 0x0a12_3456_u32.to_be(),
        byte_cnt: 8_u32.to_be(),
        ..mlx5_cqe64::default()
    }
}

#[test]
fn an_entry_is_taken_on_its_own_lap_alone() {
    for at in 0..9_u16 {
        let lap = u8::from(at / 2 % 2 == 1);
        let mut queue = Queue::new(2, at.into());
        assert!(queue.ring().poll(&Host).is_none(), "{at}: never written");
        let place = usize::from(at % 2);
        queue.buf[place] = entry(mlx5_cqe_opcode::REQ, lap ^ 1, at);
        assert!(queue.ring().poll(&Host).is_none(), "{at}: of the other lap");
        queue.buf[place] = entry(mlx5_cqe_opcode::REQ, lap, at);
        let mut ring = queue.ring();
        let done = ring.poll(&Host).expect("an entry of this lap");
        assert_eq!((done.wqe_counter(), done.qp_num()), (at, 0x12_3456));
        assert_eq!(
            (done.opcode(), done.syndrome()),
            (mlx5_cqe_opcode::REQ, None)
        );
        assert!(done.inline_data().is_none());
        // Its place is the queue's until it is dropped.
        assert_eq!(queue.record[0], u32::from(at).to_be());
        drop(done);
        assert_eq!(queue.record[0], (u32::from(at) + 1).to_be());
    }
}

#[test]
fn a_failure_says_why() {
    let mut queue = Queue::new(1, 0);
    let mut failed = entry(mlx5_cqe_opcode::REQ_ERR, 0, 3);
    // The two bytes before the pair's number: the firmware's code, then the syndrome.
    failed.timestamp = u64::from_ne_bytes([0, 0, 0, 0, 0, 0, 0x88, 0x13]);
    queue.buf[0] = failed;
    let mut ring = queue.ring();
    let done = ring.poll(&Host).unwrap();
    assert_eq!(done.syndrome(), Some(mlx5_cqe_syndrome::REMOTE_ACCESS_ERR));
    assert_eq!(done.vendor_syndrome(), Some(0x88));
}

#[test]
fn a_small_answer_is_read_in_place() {
    let mut queue = Queue::new(1, 0);
    queue.buf[0] = entry(mlx5_cqe_opcode::REQ, 0x4, 0);
    let place = queue.buf.as_mut_ptr().cast::<[u8; 8]>();
    // SAFETY: the entry's first 8 bytes.
    unsafe { place.write([1, 2, 3, 4, 5, 6, 7, 8]) };
    let mut ring = queue.ring();
    let done = ring.poll(&Host).unwrap();
    assert_eq!(done.inline_data(), Some(&[1, 2, 3, 4, 5, 6, 7, 8][..]));
}

#[test]
fn an_arm_names_the_events_taken_what_it_waits_for_and_the_consumer_index() {
    let mut queue = Queue::new(1, 0x00ab_cdef);
    let mut ring = queue.ring();
    for (which, word) in [
        (Arm::Next, 0x00ab_cdef_u32),
        (Arm::Solicited, 0x11ab_cdef),
        (Arm::Next, 0x20ab_cdef),
        (Arm::Next, 0x30ab_cdef),
        (Arm::Solicited, 0x01ab_cdef),
    ] {
        // SAFETY: there is no card: the words are only stored.
        unsafe { ring.arm(which) };
        assert_eq!(queue.record[1], word.to_be());
        let rung = (u64::from(word) << 32) | 0x77;
        assert_eq!(queue.page[4], rung.to_be());
        ring.count_event();
    }
}
