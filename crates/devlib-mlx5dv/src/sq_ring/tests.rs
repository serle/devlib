//! The send queue over memory of the test's own: what a request looks like byte for byte, the
//! wrap, the room, and how the register is rung.

use core::num::NonZeroU64;

use super::{Segment, SqRing};
use crate::abi::mlx5dv_qp;
use crate::{Local, MsgLen, Region, Remote, Wqe};

/// A pair's number.
const PAIR: u32 = 0x12_3456;

/// The memory a send queue is made of.
struct Queue {
    buf: Vec<Segment>,
    record: Vec<u32>,
    /// Two halves of 128 bytes.
    register: Vec<u64>,
}

impl Queue {
    fn new(blocks: usize, posted: u32) -> Self {
        Self {
            buf: (0..blocks * 4).map(|_| Segment([0xaa; 16])).collect(),
            record: vec![0, posted.to_be()],
            register: vec![0; 32],
        }
    }

    fn ring(&mut self) -> SqRing {
        let mut at = mlx5dv_qp {
            dbrec: self.record.as_mut_ptr(),
            ..mlx5dv_qp::default()
        };
        at.sq.wqe_cnt = u32::try_from(self.buf.len() / 4).unwrap();
        at.sq.buf = self.buf.as_mut_ptr().cast();
        at.bf.reg = self.register.as_mut_ptr().cast();
        at.bf.size = 128;
        // SAFETY: memory of this value's own, which outlives every test's use of the ring; its
        // length is a power of two; nothing else posts.
        unsafe { SqRing::new(&at, PAIR) }
    }
}

/// `segments` segments from block `at` on, wrapped, as the card reads them.
fn bytes(queue: &Queue, at: usize, segments: usize) -> Vec<u8> {
    let place = |i| (at * 4 + i) % queue.buf.len();
    (0..segments).flat_map(|i| queue.buf[place(i)].0).collect()
}

/// Posts and says whether it fitted.
fn post(ring: &mut SqRing, wqe: &Wqe<'_>) -> bool {
    // SAFETY: there is no card: the request is only written.
    unsafe { ring.post(wqe) }
}

fn local(len: u32) -> Local<'static> {
    let whole = NonZeroU64::new(4096).unwrap();
    let region = Region::new(0x1122_3344_5566_7700, whole, 0xa1b2_c3d4, MsgLen::MAX);
    region.local(0x88, MsgLen::new(len).unwrap()).unwrap()
}

const REMOTE: Remote = Remote {
    iova: 0x0102_0304_0506_0708,
    rkey: 0x1a2b_3c4d,
};

#[test]
#[rustfmt::skip]
fn a_signalled_send_is_a_control_and_a_data_segment() {
    let mut queue = Queue::new(4, 1);
    let mut ring = queue.ring();
    assert!(post(&mut ring, &Wqe::send_imm(local(0x64), 0xdead_beef).signalled().fenced()));
    assert_eq!(bytes(&queue, 1, 2), [
        // Block 1, SEND_IMM; the pair and 2 segments; FENCE | CQ_UPDATE; the immediate.
        0, 0, 1, 0x0b,  0x12, 0x34, 0x56, 2,  0, 0, 0, 0x88,  0xde, 0xad, 0xbe, 0xef,
        0, 0, 0, 0x64,  0xa1, 0xb2, 0xc3, 0xd4,  0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88,
    ]);
    assert_eq!(queue.record, [0, 2_u32.to_be()]);
}

#[test]
#[rustfmt::skip]
fn a_compare_and_swap_is_four_segments() {
    let mut queue = Queue::new(2, 0);
    let mut ring = queue.ring();
    assert!(post(&mut ring, &Wqe::atomic_cs(local(8), REMOTE, 0x22, 0x11)));
    assert_eq!(bytes(&queue, 0, 4), [
        0, 0, 0, 0x11,  0x12, 0x34, 0x56, 4,  0, 0, 0, 8,  0, 0, 0, 0,
        1, 2, 3, 4, 5, 6, 7, 8,  0x1a, 0x2b, 0x3c, 0x4d,  0, 0, 0, 0,
        // What is stored, then what is compared.
        0, 0, 0, 0, 0, 0, 0, 0x11,  0, 0, 0, 0, 0, 0, 0, 0x22,
        0, 0, 0, 8,  0xa1, 0xb2, 0xc3, 0xd4,  0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88,
    ]);
}

#[test]
fn every_opcode_and_segment_count_is_the_cards() {
    let cases: [(Wqe<'_>, [u8; 3]); 11] = [
        (Wqe::send_empty(), [0x0a, 1, 0]),
        (Wqe::send_imm_empty(5).solicited(), [0x0b, 1, 2]),
        (Wqe::send(local(1)), [0x0a, 2, 0]),
        (Wqe::rdma_write(local(1), REMOTE), [0x08, 3, 0]),
        (Wqe::rdma_write_imm(local(1), REMOTE, 5), [0x09, 3, 0]),
        (Wqe::rdma_write_empty(REMOTE), [0x08, 2, 0]),
        (Wqe::rdma_write_imm_empty(REMOTE, 5), [0x09, 2, 0]),
        (Wqe::rdma_read(local(1), REMOTE), [0x10, 3, 8]),
        (Wqe::rdma_read_empty(REMOTE), [0x10, 2, 8]),
        (Wqe::atomic_fa(local(8), REMOTE, 1), [0x12, 4, 8]),
        // No bytes are no inline segment.
        (Wqe::send_inline(&[]), [0x0a, 1, 0]),
    ];
    for (wqe, expected) in cases {
        let mut queue = Queue::new(1, 0);
        let mut ring = queue.ring();
        assert!(post(&mut ring, &wqe));
        let control = bytes(&queue, 0, 1);
        assert_eq!([control[3], control[7], control[11]], expected, "{wqe:?}");
    }
}

#[test]
fn inline_data_of_every_length_lands_whole_wherever_it_starts() {
    let data: Vec<u8> = (1..=200).collect();
    // Miri takes minutes for them all.
    let step = if cfg!(miri) { 37 } else { 1 };
    for (start, len) in (0..8).flat_map(|s| (1..=200).step_by(step).map(move |l| (s, l))) {
        let data = &data[..len];
        for (wqe, head) in [
            (Wqe::send_inline(data), 1),
            (Wqe::rdma_write_inline(data, REMOTE), 2),
        ] {
            let mut queue = Queue::new(8, start);
            let mut ring = queue.ring();
            assert!(post(&mut ring, &wqe));
            let segments = head + (len + 4).div_ceil(16);
            assert_eq!((8 - ring.room()) as usize, segments.div_ceil(4));
            let whole = bytes(&queue, start as usize, 32);
            assert_eq!(usize::from(whole[7]), segments);
            let (_, wrote) = whole.split_at(head * 16);
            let marked = u32::try_from(len).unwrap() | 0x8000_0000;
            assert_eq!(wrote[..4], marked.to_be_bytes());
            assert_eq!(wrote[4..4 + len], *data);
            // What follows the request is not touched.
            assert!(whole[segments * 16..].iter().all(|b| *b == 0xaa));
        }
    }
}

#[test]
fn a_full_queue_writes_and_rings_nothing() {
    let mut queue = Queue::new(2, 0);
    let mut ring = queue.ring();
    assert!(post(&mut ring, &Wqe::send_empty()));
    // Two blocks, and one is free.
    assert!(!post(&mut ring, &Wqe::send_inline(&[1; 45])));
    assert_eq!(ring.room(), 1);
    assert!(bytes(&queue, 1, 4).iter().all(|b| *b == 0xaa));
    assert_eq!(queue.record[1], 1_u32.to_be());
    assert_eq!(queue.register[16], 0);
}

#[test]
fn the_halves_of_the_register_are_rung_in_turn_with_the_first_eight_bytes() {
    let mut queue = Queue::new(4, 0);
    let mut ring = queue.ring();
    let mut expected = [0; 32];
    for at in 0..3_usize {
        assert!(post(&mut ring, &Wqe::send_empty()));
        let first = bytes(&queue, at, 1)[..8].try_into().unwrap();
        expected[at % 2 * 16] = u64::from_ne_bytes(first);
        assert_eq!(queue.register, expected);
    }
}

#[test]
fn a_completion_gives_back_every_block_up_to_its_requests_last() {
    // The card's counters pass their 16 bits on the way.
    let mut queue = Queue::new(8, 0xfffc);
    let mut ring = queue.ring();
    assert!(post(&mut ring, &Wqe::send_empty()));
    assert!(post(&mut ring, &Wqe::send_inline(&[1; 100])));
    assert!(post(&mut ring, &Wqe::send_empty()));
    assert_eq!(ring.room(), 4);
    // The second, which took two blocks: the first goes with it.
    ring.retire(0xfffd);
    assert_eq!(ring.room(), 7);
    // Given before, not yet posted, or of no request: nothing.
    for counter in [0xfffc, 0xfffd, 0x0000, 0x8000] {
        ring.retire(counter);
        assert_eq!(ring.room(), 7, "{counter:#x}");
    }
    ring.retire(0xffff);
    assert_eq!(ring.room(), 8);
    for _ in 0..8 {
        assert!(post(&mut ring, &Wqe::send_empty()));
    }
    assert_eq!(ring.room(), 0);
    ring.retire(7);
    assert_eq!(ring.room(), 8);
    assert_eq!(queue.record[1], 8_u32.to_be());
}

#[test]
fn a_short_request_is_copied_into_the_register_whole_where_that_was_asked_for() {
    // From the last block, so that the copy wraps.
    let mut queue = Queue::new(4, 3);
    let mut ring = queue.ring();
    // SAFETY: the register is the test's own memory.
    assert!(unsafe { ring.push() });
    assert!(post(&mut ring, &Wqe::send_inline(&[7; 100])));
    let pushed: Vec<u8> = queue
        .register
        .iter()
        .flat_map(|w| w.to_ne_bytes())
        .collect();
    assert_eq!(pushed[..128], bytes(&queue, 3, 8));
    assert_eq!(pushed[128..], [0; 128]);

    // One segment, or more than a half holds: 8 bytes.
    for long in [&[][..], &[7; 120]] {
        queue.register.fill(0);
        let mut ring = queue.ring();
        // SAFETY: as above.
        assert!(unsafe { ring.push() });
        let at = u32::from_be(queue.record[1]) as usize % 4;
        assert!(post(&mut ring, &Wqe::send_inline(long)));
        let first: [u8; 8] = bytes(&queue, at, 1)[..8].try_into().unwrap();
        assert_eq!(queue.register[0], u64::from_ne_bytes(first));
        assert!(queue.register[1..].iter().all(|word| *word == 0));
    }
}
