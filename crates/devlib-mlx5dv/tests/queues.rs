//! The attached queues on a real card: every kind of request and what lands, failures, both
//! rings wrapping, answers carried in a completion, and events. Two pairs of one port are
//! connected to each other, so what is sent goes through the card and back.
//!
//! Needs the feature `test_hw`. Where a library, a ConnectX or a RoCE v2 address is absent,
//! each test says so and passes.

#![cfg(feature = "test_hw")]

mod common;

use core::ptr;
use std::os::fd::{AsFd, AsRawFd};
use std::time::{Duration, Instant};

use common::{DEPTH, INLINE, Link, Rig};
use devlib_ibverbs::abi;
use devlib_ibverbs::{CompChannel, Cq as VerbsCq, Qp};
use devlib_mlx5dv::abi::{mlx5_cqe_opcode, mlx5_cqe_syndrome};
use devlib_mlx5dv::{self as mlx5dv, Arm, Cq, Local, MsgLen, PostError, Remote, Sq, Wqe};
use worldports::World;
use worldports_host::Host;

/// How long any one request may take.
const PATIENCE: Duration = Duration::from_secs(10);

/// Where the sending side's bytes lie, and the peer's.
const OWN: usize = 0;
const PEER: usize = 4096;

/// A link whose near side is attached.
struct Ends<W: World> {
    sq: Sq<W>,
    cq: Cq<W>,
    far: Qp<W>,
    receives: VerbsCq<W>,
}

impl<W: World> Ends<W> {
    fn new(rig: &Rig<W>, sq_sig_all: bool) -> Self {
        let Link {
            near,
            far,
            receives,
        } = rig.link(|spec| spec.sq_sig_all = sq_sig_all);
        let (sq, cq) = mlx5dv::attach(&rig.direct, &rig.verbs, near.0, near.1)
            .unwrap_or_else(|e| panic!("{e}"));
        Self {
            sq,
            cq,
            far: far.0,
            receives,
        }
    }

    /// Has requests copied into the card's register.
    fn push(mut self) -> Self {
        // SAFETY: the context has two pairs, so each has a register of its own.
        assert!(unsafe { self.sq.push_requests() });
        self
    }

    /// Posts a request.
    fn post(&mut self, wqe: &Wqe<'_>) -> Result<(), PostError> {
        // SAFETY: the memory is the rig's, never freed and deregistered after the pair is gone;
        // the test reads it only once the request completed; nothing sends through verbs.
        unsafe { self.sq.post(wqe) }
    }

    /// The next completion, given to the send queue.
    fn done(&mut self) -> Done {
        let start = Instant::now();
        loop {
            if let Some(cqe) = self.cq.poll() {
                self.sq.retire(&cqe);
                return Done {
                    opcode: cqe.opcode(),
                    syndrome: cqe.syndrome(),
                    carried: cqe.inline_data().map(<[u8]>::to_vec),
                };
            }
            assert!(start.elapsed() < PATIENCE, "no completion");
        }
    }

    /// Posts, and waits for a completion that says it succeeded.
    fn run(&mut self, wqe: &Wqe<'_>) -> Done {
        self.post(wqe).expect("room");
        let done = self.done();
        assert_eq!((done.opcode, done.syndrome), (mlx5_cqe_opcode::REQ, None));
        done
    }
}

/// What a completion said.
struct Done {
    opcode: mlx5_cqe_opcode,
    syndrome: Option<mlx5_cqe_syndrome>,
    carried: Option<Vec<u8>>,
}

/// Posts a receive of `len` bytes at `at` on `qp`, through verbs.
fn receive<W: World>(rig: &Rig<W>, qp: &Qp<W>, at: usize, len: u32) {
    let mut sge = abi::ibv_sge {
        addr: rig.mr.iova() + at as u64,
        length: len,
        lkey: rig.mr.lkey(),
    };
    let mut wr = abi::ibv_recv_wr {
        wr_id: 7,
        next: ptr::null_mut(),
        sg_list: &raw mut sge,
        num_sge: 1,
    };
    let mut bad = ptr::null_mut();
    // SAFETY: the pair is live and of the path's device; the memory is registered and never
    // freed.
    let code = unsafe { rig.path.post_recv(qp.as_ptr(), &raw mut wr, &raw mut bad) };
    assert_eq!(code, 0, "post_recv");
}

/// The next receive's completion.
fn received<W: World>(rig: &Rig<W>, cq: &VerbsCq<W>) -> abi::ibv_wc {
    let start = Instant::now();
    let mut wc = abi::ibv_wc::default();
    loop {
        // SAFETY: the queue is live and of the path's device, and `wc` has room for one.
        let polled = unsafe { rig.path.poll_cq(cq.as_ptr(), 1, &raw mut wc) };
        if polled == 1 {
            assert_eq!(wc.status, abi::ibv_wc_status::SUCCESS);
            return wc;
        }
        assert_eq!(polled, 0);
        assert!(start.elapsed() < PATIENCE, "nothing received");
    }
}

fn len(bytes: usize) -> MsgLen {
    MsgLen::try_from(bytes).expect("a message's length")
}

/// `bytes` of the rig's memory at `at`, for `sq`.
fn local<'r, W: World>(rig: &'r Rig<W>, sq: &Sq<W>, at: usize, bytes: usize) -> Local<'r> {
    let region = sq.region(&rig.mr).expect("one domain");
    region.local(at as u64, len(bytes)).expect("inside")
}

/// The peer's bytes at `at`.
fn remote<W: World>(rig: &Rig<W>, at: usize) -> Remote {
    Remote {
        iova: rig.mr.iova() + at as u64,
        rkey: rig.mr.rkey(),
    }
}

/// `n` bytes that differ from their neighbours and from another `seed`'s.
fn pattern(n: usize, seed: usize) -> Vec<u8> {
    (0..n)
        .map(|i| ((i * 7 + seed * 31 + 1) % 251).to_le_bytes()[0])
        .collect()
}

#[test]
fn every_send_is_received_whole_with_its_immediate() {
    let Some(rig) = Rig::open(&Host) else { return };
    let mut ends = Ends::new(&rig, false);
    let data = pattern(200, 1);
    rig.fill(OWN, &data);
    let own = local(&rig, &ends.sq, OWN, 200);
    let cases: [(Wqe<'_>, &[u8], Option<u32>); 5] = [
        (Wqe::send(own), &data, None),
        (Wqe::send_imm(own, 0x0102_0304), &data, Some(0x0102_0304)),
        (Wqe::send_inline(&data[..61]), &data[..61], None),
        (Wqe::send_empty(), &[], None),
        (Wqe::send_imm_empty(9).solicited(), &[], Some(9)),
    ];
    for (wqe, expected, imm) in cases {
        rig.fill(PEER, &[0; 256]);
        receive(&rig, &ends.far, PEER, 256);
        ends.run(&wqe.signalled());
        let wc = received(&rig, &ends.receives);
        assert_eq!(wc.byte_len as usize, expected.len(), "{wqe:?}");
        assert_eq!(rig.read(PEER, expected.len()), expected);
        let with = wc.wc_flags & abi::ibv_wc_flags::WITH_IMM.bits() != 0;
        assert_eq!(with.then(|| u32::from_be(wc.imm_data)), imm);
    }
}

#[test]
fn the_pairs_receives_stay_verbs_own() {
    let Some(rig) = Rig::open(&Host) else { return };
    let mut ends = Ends::new(&rig, false);
    receive(&rig, ends.sq.qp(), OWN, 64);
    // The far side sends through verbs.
    let data = pattern(64, 2);
    rig.fill(PEER, &data);
    let mut sge = abi::ibv_sge {
        addr: rig.mr.iova() + PEER as u64,
        length: 64,
        lkey: rig.mr.lkey(),
    };
    let mut wr = abi::ibv_send_wr {
        sg_list: &raw mut sge,
        num_sge: 1,
        opcode: abi::ibv_wr_opcode::SEND,
        ..abi::ibv_send_wr::default()
    };
    let mut bad = ptr::null_mut();
    // SAFETY: the pair is live and of the path's device; the memory is registered and never
    // freed.
    let code = unsafe { (rig.path).post_send(ends.far.as_ptr(), &raw mut wr, &raw mut bad) };
    assert_eq!(code, 0, "post_send");
    assert_eq!(received(&rig, &ends.receives).byte_len, 64);
    assert_eq!(rig.read(OWN, 64), data);
    // And the attached side still sends.
    ends.run(&Wqe::rdma_write_inline(&[5; 8], remote(&rig, PEER)).signalled());
    assert_eq!(rig.read(PEER, 8), [5; 8]);
}

#[test]
fn the_peers_memory_is_written_and_read() {
    let Some(rig) = Rig::open(&Host) else { return };
    let mut ends = Ends::new(&rig, false);
    let data = pattern(1000, 3);
    rig.fill(OWN, &data);
    let own = local(&rig, &ends.sq, OWN, 1000);
    ends.run(&Wqe::rdma_write(own, remote(&rig, PEER)).signalled());
    assert_eq!(rig.read(PEER, 1000), data);

    receive(&rig, &ends.far, PEER + 2048, 64);
    let data = pattern(1000, 4);
    rig.fill(OWN, &data);
    ends.run(&Wqe::rdma_write_imm(own, remote(&rig, PEER), 77).signalled());
    let wc = received(&rig, &ends.receives);
    assert_eq!(
        (wc.opcode, wc.byte_len),
        (abi::ibv_wc_opcode::RECV_RDMA_WITH_IMM, 1000)
    );
    assert_eq!(u32::from_be(wc.imm_data), 77);
    assert_eq!(rig.read(PEER, 1000), data);

    let data = pattern(1000, 5);
    rig.fill(PEER, &data);
    let read = ends.run(&Wqe::rdma_read(own, remote(&rig, PEER)));
    assert!(read.carried.is_none());
    assert_eq!(rig.read(OWN, 1000), data);

    ends.run(&Wqe::rdma_write_empty(remote(&rig, PEER)).signalled());
    ends.run(&Wqe::rdma_read_empty(remote(&rig, PEER)));
}

#[test]
fn an_atomic_answers_what_the_peer_held_in_this_machines_byte_order() {
    let Some(rig) = Rig::open(&Host) else { return };
    let mut ends = Ends::new(&rig, false);
    let old = local(&rig, &ends.sq, OWN, 8);
    let there = remote(&rig, PEER);
    let first = 0x0102_0304_0506_0708_u64;
    rig.fill(PEER, &first.to_ne_bytes());
    let peer = |rig: &Rig<Host>| u64::from_ne_bytes(rig.read(PEER, 8).try_into().unwrap());
    let own = |rig: &Rig<Host>| u64::from_ne_bytes(rig.read(OWN, 8).try_into().unwrap());

    ends.run(&Wqe::atomic_fa(old, there, 0x10));
    assert_eq!((own(&rig), peer(&rig)), (first, first + 0x10));
    // It does not hold what is compared: nothing is stored.
    ends.run(&Wqe::atomic_cs(old, there, first, 99));
    assert_eq!((own(&rig), peer(&rig)), (first + 0x10, first + 0x10));
    ends.run(&Wqe::atomic_cs(old, there, first + 0x10, 99));
    assert_eq!((own(&rig), peer(&rig)), (first + 0x10, 99));
}

#[test]
fn a_pair_of_sq_sig_all_may_carry_a_small_answer_in_its_completion() {
    let Some(rig) = Rig::open(&Host) else { return };
    let mut ends = Ends::new(&rig, true);
    let data = pattern(64, 6);
    rig.fill(PEER, &data);
    // Of 32 bytes or fewer the answer is in the completion, or in memory on a card without it.
    for bytes in [1, 8, 31, 32, 33, 64] {
        rig.fill(OWN, &[0; 64]);
        let own = local(&rig, &ends.sq, OWN, bytes);
        let done = ends.run(&Wqe::rdma_read(own, remote(&rig, PEER)));
        let carried = done.carried.is_some();
        assert!(bytes <= 32 || !carried);
        let answer = done.carried.unwrap_or_else(|| rig.read(OWN, bytes));
        assert_eq!(answer, data[..bytes], "carried: {carried}");
        println!("queues: a read of {bytes} bytes: in the completion: {carried}");
    }
    let held = 0x0102_0304_0506_0708_u64;
    rig.fill(PEER, &held.to_ne_bytes());
    let own = local(&rig, &ends.sq, OWN, 8);
    let done = ends.run(&Wqe::atomic_fa(own, remote(&rig, PEER), 1));
    println!(
        "queues: an atomic's answer: in the completion: {}",
        done.carried.is_some()
    );
    match done.carried {
        Some(carried) => assert_eq!(carried, held.to_be_bytes()),
        None => assert_eq!(rig.read(OWN, 8), held.to_ne_bytes()),
    }
    // `sq_sig_all` makes no request here complete.
    ends.post(&Wqe::rdma_write_empty(remote(&rig, PEER)))
        .expect("room");
    ends.run(&Wqe::rdma_read_empty(remote(&rig, PEER)));
    assert!(ends.cq.poll().is_none());
}

#[test]
fn a_failure_says_why_and_every_request_after_it_is_flushed() {
    let Some(rig) = Rig::open(&Host) else { return };
    let mut ends = Ends::new(&rig, false);
    let room = ends.sq.room();
    let mut nowhere = remote(&rig, PEER);
    nowhere.rkey ^= 0xff00;
    ends.post(&Wqe::rdma_write_inline(&[1; 8], nowhere))
        .expect("room");
    for _ in 0..3 {
        ends.post(&Wqe::send_inline(&[2; 100])).expect("room");
    }
    let first = ends.done();
    assert_eq!(first.opcode, mlx5_cqe_opcode::REQ_ERR);
    assert_eq!(first.syndrome, Some(mlx5_cqe_syndrome::REMOTE_ACCESS_ERR));
    // None asked for a completion, and each has one.
    for _ in 0..3 {
        assert_eq!(ends.done().syndrome, Some(mlx5_cqe_syndrome::WR_FLUSH_ERR));
    }
    assert!(ends.cq.poll().is_none());
    assert_eq!(ends.sq.room(), room);
}

#[test]
fn inline_data_of_every_length_lands_whole_at_every_place_of_the_queue() {
    let Some(rig) = Rig::open(&Host) else { return };
    let (rung, pushed) = (Ends::new(&rig, false), Ends::new(&rig, false).push());
    for (round, mut ends) in [rung, pushed].into_iter().enumerate() {
        // Each length takes another place of the queue than the one before.
        for n in 1..=INLINE as usize {
            let data = pattern(n, n + round);
            rig.fill(PEER, &[0xee; 256]);
            ends.run(&Wqe::rdma_write_inline(&data, remote(&rig, PEER)).signalled());
            assert_eq!(rig.read(PEER, n), data, "{n} bytes");
            assert_eq!(rig.read(PEER + n, 256 - n), vec![0xee; 256 - n]);
        }
    }
}

#[test]
fn both_rings_and_the_cards_counters_wrap() {
    let Some(rig) = Rig::open(&Host) else { return };
    println!("queues: rung: {}", wraps(&rig, Ends::new(&rig, false)));
    let pushed = Ends::new(&rig, false).push();
    println!("queues: pushed: {}", wraps(&rig, pushed));
}

/// Writes until every counter has wrapped, and says how it went.
fn wraps(rig: &Rig<Host>, mut ends: Ends<Host>) -> String {
    rig.fill(PEER, &[0; 64]);
    let room = ends.sq.room();
    let (mut full, mut completions) = (0_u32, 0_u32);
    // Past the card's 16 bits more than twice, with one request in eight signalled.
    for i in 0_u32..150_000 {
        let bytes = i.to_ne_bytes();
        let place = PEER + (i as usize % 16) * 4;
        let mut wqe = Wqe::rdma_write_inline(&bytes, remote(rig, place));
        if i % 8 == 7 {
            wqe = wqe.signalled();
        }
        while let Err(e) = ends.post(&wqe) {
            assert_eq!(e, PostError::Full);
            full += 1;
            assert_eq!(ends.done().syndrome, None);
            completions += 1;
        }
    }
    while completions < 150_000 / 8 {
        assert_eq!(ends.done().syndrome, None);
        completions += 1;
    }
    assert!(ends.cq.poll().is_none());
    assert_eq!(ends.sq.room(), room);
    let last: Vec<u8> = (150_000_u32 - 16..150_000)
        .map(|i| (i % 16, i))
        .collect::<std::collections::BTreeMap<_, _>>()
        .into_values()
        .flat_map(u32::to_ne_bytes)
        .collect();
    assert_eq!(rig.read(PEER, 64), last);
    format!("150000 writes, {completions} completions, {full} times full, {room} blocks")
}

#[test]
fn an_armed_queue_raises_one_event_and_can_be_armed_again_once_it_is_taken() {
    let Some(rig) = Rig::open(&Host) else { return };
    let channel = CompChannel::new(&rig.verbs, rig.pd.device()).expect("a channel");
    let (sends, receives) = (rig.cq(1023, Some(&channel)), rig.cq(DEPTH, None));
    let qp = rig.qp(rig.spec(&sends, &receives));
    rig.connect(&qp, &qp);
    let (mut sq, mut cq) =
        mlx5dv::attach(&rig.direct, &rig.verbs, qp, sends).unwrap_or_else(|e| panic!("{e}"));
    let fd = channel.as_fd().as_raw_fd();
    let write = |sq: &mut Sq<Host>| {
        let wqe = Wqe::rdma_write_inline(&[1; 4], remote(&rig, PEER)).signalled();
        // SAFETY: the peer's memory is the rig's, and nothing sends through verbs.
        unsafe { sq.post(&wqe) }.expect("room");
    };
    // More than the two bits the card counts events in.
    for round in 0..6 {
        cq.arm(Arm::Next);
        assert!(!readable(fd, 20), "{round}: an event with no completion");
        write(&mut sq);
        assert!(readable(fd, 5000), "{round}: no event");
        let (mut of, mut word) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: the channel is live and both out arguments are valid for a write.
        let got =
            unsafe { (rig.verbs).ibv_get_cq_event(channel.as_ptr(), &raw mut of, &raw mut word) };
        assert_eq!(got, 0);
        assert_eq!(of, cq.as_ptr());
        // SAFETY: the event names the live queue, which was answered this one event.
        unsafe { rig.verbs.ibv_ack_cq_events(of, 1) };
        cq.event_taken();
        let cqe = cq.poll().expect("what the event was for");
        sq.retire(&cqe);
        drop(cqe);
        // Not armed: a completion raises none.
        write(&mut sq);
        assert!(!readable(fd, 20), "{round}: an event nobody asked for");
        let cqe = cq.poll().expect("the second write's");
        sq.retire(&cqe);
    }
    // A success is not solicited; a failure is always worth waking for.
    cq.arm(Arm::Solicited);
    write(&mut sq);
    assert!(!readable(fd, 20), "a completion that was not solicited");
    let cqe = cq.poll().expect("it is there all the same");
    sq.retire(&cqe);
    drop(cqe);
    let nowhere = Remote { iova: 0, rkey: 0 };
    // SAFETY: the card refuses the request.
    unsafe { sq.post(&Wqe::rdma_write_inline(&[1; 4], nowhere)) }.expect("room");
    assert!(readable(fd, 5000), "no event for a failure");
    let (mut of, mut word) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: as above.
    let got = unsafe { (rig.verbs).ibv_get_cq_event(channel.as_ptr(), &raw mut of, &raw mut word) };
    assert_eq!(got, 0);
    // SAFETY: as above.
    unsafe { rig.verbs.ibv_ack_cq_events(of, 1) };
}

/// Waits until `fd` is readable, at most `ms` milliseconds; whether it became so.
fn readable(fd: i32, ms: i32) -> bool {
    let mut poll = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one live `pollfd`.
    let ready = unsafe { libc::poll(&raw mut poll, 1, ms) };
    ready == 1 && poll.revents & libc::POLLIN != 0
}
