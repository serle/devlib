//! How long a message takes between two ports of a cabled pair, sent by the attached queue and
//! by verbs' `post_send`: one side of it. Both sides spin on their memory and answer each
//! message with one of the same 32 bytes, written into the peer's memory by a request that
//! carries them. The two ways take turns in one run, on two pairs of the same card, so both
//! meet the same machine.
//!
//! The test needs the feature `test_hw`, changes no setting, and is run by verbs' script, built
//! as a program is released:
//!
//! ```text
//! CARGO_PROFILE_TEST_OPT_LEVEL=3 CARGO_PROFILE_DEV_OPT_LEVEL=3 \
//! CARGO_PROFILE_TEST_DEBUG_ASSERTIONS=false CARGO_PROFILE_DEV_DEBUG_ASSERTIONS=false \
//!     ../devlib-ibverbs/tests/traffic.sh devlib-mlx5dv latency
//! ```
//!
//! It asserts that every message arrived and that the attached queue's post is the cheaper one;
//! the figures are its one line. Started without a port, it says so and passes.

#![cfg(feature = "test_hw")]

mod common;
#[path = "../../devlib-ibverbs/tests/common/peer.rs"]
mod peer;

use core::arch::x86_64::{__rdtscp, _rdtsc};
use core::ptr;
use std::time::{Duration, Instant};

use common::Rig;
use devlib::test_util::absent;
use devlib_ibverbs::abi;
use devlib_ibverbs::{Cq as VerbsCq, Qp};
use devlib_mlx5dv::{self as mlx5dv, Cq, Remote, Sq, Wqe};
use peer::{Peer, Side};
use worldports_host::Host;

/// The TCP port the two sides meet on.
const MEET: u16 = 47_223;
/// How long any one step may take before the test gives up.
const PATIENCE: Duration = Duration::from_secs(20);
/// How many turns each way gets, and how many messages go each way in one.
const TURNS: usize = 20;
/// As [`TURNS`].
const ROUNDS: usize = 10_000;
/// The first messages of a turn, which are not measured.
const WARM: usize = 500;
/// One request in this many asks for a completion.
const SIGNALLED: u64 = 32;
/// How long a message is, its number in the last 8 bytes.
const MESSAGE: usize = 32;

/// What one side tells the other: its two pairs, and where its memory is.
#[derive(Clone, Copy)]
struct Hello {
    pairs: [u32; 2],
    rkey: u32,
    iova: u64,
    gid: [u8; 16],
}

impl Hello {
    fn to_bytes(self) -> [u8; 36] {
        let mut bytes = [0; 36];
        bytes[..4].copy_from_slice(&self.pairs[0].to_be_bytes());
        bytes[4..8].copy_from_slice(&self.pairs[1].to_be_bytes());
        bytes[8..12].copy_from_slice(&self.rkey.to_be_bytes());
        bytes[12..20].copy_from_slice(&self.iova.to_be_bytes());
        bytes[20..].copy_from_slice(&self.gid);
        bytes
    }

    fn from_bytes(bytes: [u8; 36]) -> Self {
        let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
        Self {
            pairs: [word(0), word(4)],
            rkey: word(8),
            iova: u64::from_be_bytes(bytes[12..20].try_into().expect("8 bytes")),
            gid: bytes[20..].try_into().expect("16 bytes"),
        }
    }
}

/// A way to write 32 bytes into the peer's memory.
trait Writer {
    /// Posts the write, and takes what completed.
    fn write(&mut self, message: &[u8; MESSAGE], signalled: bool);
    /// Takes a completion if there is one.
    fn reap(&mut self);
}

/// The attached queue.
struct Direct {
    sq: Sq<Host>,
    cq: Cq<Host>,
    to: Remote,
}

impl Writer for Direct {
    #[inline(always)]
    fn write(&mut self, message: &[u8; MESSAGE], signalled: bool) {
        let mut wqe = Wqe::rdma_write_inline(message, self.to);
        if signalled {
            wqe = wqe.signalled();
        }
        // SAFETY: the request copies its bytes; the peer gave the address to be written; nothing
        // sends on the pair through verbs.
        unsafe { self.sq.post(&wqe) }.expect("room");
    }

    #[inline(always)]
    fn reap(&mut self) {
        if let Some(cqe) = self.cq.poll() {
            self.sq.retire(&cqe);
            assert_eq!(cqe.syndrome(), None);
        }
    }
}

/// verbs' own queue, through the provider's functions.
struct Verbs {
    path: devlib_ibverbs::Bound<Host, common::Path>,
    qp: Qp<Host>,
    cq: VerbsCq<Host>,
    to: Remote,
}

impl Writer for Verbs {
    #[inline(always)]
    fn write(&mut self, message: &[u8; MESSAGE], signalled: bool) {
        let mut sge = abi::ibv_sge {
            addr: message.as_ptr() as u64,
            length: 32,
            lkey: 0,
        };
        let mut flags = abi::ibv_send_flags::INLINE;
        if signalled {
            flags |= abi::ibv_send_flags::SIGNALED;
        }
        let mut wr = abi::ibv_send_wr {
            sg_list: &raw mut sge,
            num_sge: 1,
            opcode: abi::ibv_wr_opcode::RDMA_WRITE,
            send_flags: flags.bits(),
            ..abi::ibv_send_wr::default()
        };
        wr.wr.rdma = abi::ibv_send_wr_rdma {
            remote_addr: self.to.iova,
            rkey: self.to.rkey,
        };
        let mut bad = ptr::null_mut();
        // SAFETY: the pair is live and of the path's device; the request copies its bytes, and
        // the peer gave the address to be written.
        let code = unsafe { (self.path).post_send(self.qp.as_ptr(), &raw mut wr, &raw mut bad) };
        assert_eq!(code, 0, "post_send");
    }

    #[inline(always)]
    fn reap(&mut self) {
        let mut wc = abi::ibv_wc::default();
        // SAFETY: the queue is live and of the path's device, and `wc` has room for one.
        let polled = unsafe { self.path.poll_cq(self.cq.as_ptr(), 1, &raw mut wc) };
        assert!(polled == 0 || wc.status == abi::ibv_wc_status::SUCCESS);
    }
}

/// What was measured of one way, in clock ticks.
struct Measured {
    /// From a message's post to the answer's arrival.
    rounds: Vec<u64>,
    /// The post itself.
    posts: Vec<u64>,
}

/// The processor's clock.
#[inline(always)]
fn now() -> u64 {
    // SAFETY: every x86-64 processor has the instruction.
    unsafe { _rdtsc() }
}

/// The processor's clock, once everything before has run.
#[inline(always)]
fn after() -> u64 {
    let mut cpu = 0;
    // SAFETY: as above, and `cpu` is valid for the write.
    unsafe { __rdtscp(&raw mut cpu) }
}

/// Waits until the peer wrote message `number` at `slot`.
#[inline(always)]
fn arrives(slot: *const u64, number: u64) {
    let start = Instant::now();
    let mut spins = 0_u32;
    // SAFETY: the slot is the rig's memory, never freed; volatile, for the card writes it.
    while unsafe { slot.read_volatile() } != number {
        spins += 1;
        if spins.is_multiple_of(1 << 20) {
            assert!(
                start.elapsed() < PATIENCE,
                "message {number} did not arrive"
            );
        }
    }
}

/// One turn: the left side sends and is answered, the right side answers.
fn turn(
    way: &mut impl Writer,
    side: Side,
    slot: *const u64,
    number: &mut u64,
    measured: &mut Measured,
) {
    let mut message = [0x5a; MESSAGE];
    for round in 0..ROUNDS {
        *number += 1;
        message[MESSAGE - 8..].copy_from_slice(&number.to_ne_bytes());
        let signalled = number.is_multiple_of(SIGNALLED);
        if side == Side::Right {
            arrives(slot, *number);
        }
        let start = now();
        way.write(&message, signalled);
        let posted = after();
        if side == Side::Left {
            arrives(slot, *number);
            if round >= WARM {
                measured.rounds.push(after() - start);
            }
        }
        if round >= WARM {
            measured.posts.push(posted - start);
        }
        way.reap();
    }
}

/// Keeps the thread on one processor: the sides on two that share no core.
fn pin(side: Side) {
    let mut allowed = no_cpu();
    let size = size_of::<libc::cpu_set_t>();
    // SAFETY: `allowed` is valid for a write of its size.
    let asked = unsafe { libc::sched_getaffinity(0, size, &raw mut allowed) };
    assert_eq!(asked, 0, "sched_getaffinity");
    let cpus: Vec<usize> = (0..libc::CPU_SETSIZE as usize)
        // SAFETY: the number is below the set's size.
        .filter(|cpu| unsafe { libc::CPU_ISSET(*cpu, &allowed) })
        .collect();
    let chosen = cpus[if side == Side::Left { 4 } else { 6 } % cpus.len()];
    let mut one = no_cpu();
    // SAFETY: as above.
    unsafe { libc::CPU_SET(chosen, &mut one) };
    // SAFETY: `one` is valid for a read of its size.
    let set = unsafe { libc::sched_setaffinity(0, size, &raw const one) };
    assert_eq!(set, 0, "sched_setaffinity");
}

/// An empty set of processors.
fn no_cpu() -> libc::cpu_set_t {
    // SAFETY: the type is an array of integers.
    unsafe { core::mem::zeroed() }
}

/// The mean, the median, the 99th and the 99.9th of a hundred, in nanoseconds.
fn figures(ticks: &mut [u64], per_ns: f64, halves: f64) -> String {
    ticks.sort_unstable();
    let at = |part: f64| {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss,
            reason = "an index into the sorted ticks"
        )]
        let index = ((ticks.len() - 1) as f64 * part) as usize;
        #[expect(clippy::cast_precision_loss, reason = "a few thousand ticks")]
        let ticks = ticks[index] as f64;
        ticks / per_ns / halves
    };
    #[expect(clippy::cast_precision_loss, reason = "a mean")]
    let mean = ticks.iter().sum::<u64>() as f64 / ticks.len() as f64 / per_ns / halves;
    format!("{mean:.1}/{:.0}/{:.0}/{:.0}", at(0.5), at(0.99), at(0.999))
}

#[test]
fn a_message_sent_by_the_attached_queue_against_one_sent_by_verbs() {
    let var = |name: &str| std::env::var(format!("DEVLIB_PAIR_{name}")).ok();
    let (Some(side), Some(device), Some(gid), Some(own), Some(peer)) = (
        var("SIDE"),
        var("RDMA"),
        var("GID"),
        var("ADDR"),
        var("PEER_ADDR"),
    ) else {
        return absent("no port of a cabled pair is named: start both sides with traffic.sh");
    };
    let side = match side.as_str() {
        "left" => Side::Left,
        "right" => Side::Right,
        other => panic!("DEVLIB_PAIR_SIDE is `left` or `right`, not `{other}`"),
    };
    let gid = gid.parse().expect("DEVLIB_PAIR_GID is a small number");
    let rig = Rig::named(&Host, &device, Some(gid)).expect("the port has the address");
    let make = || {
        let (sends, receives) = (rig.cq(1023, None), rig.cq(64, None));
        (rig.qp(rig.spec(&sends, &receives)), sends)
    };
    let (attached, plain) = (make(), make());

    let mut other = Peer::meet(side, &own, &peer, MEET, PATIENCE);
    let mine = Hello {
        pairs: [attached.0.qp_num(), plain.0.qp_num()],
        rkey: rig.mr.rkey(),
        iova: rig.mr.iova(),
        gid: rig.gid.1,
    };
    let theirs = Hello::from_bytes(other.swap(mine.to_bytes()));
    rig.reach(&attached.0, theirs.pairs[0], theirs.gid);
    rig.reach(&plain.0, theirs.pairs[1], theirs.gid);
    let (mut sq, cq) = mlx5dv::attach(&rig.direct, &rig.verbs, attached.0, attached.1)
        .unwrap_or_else(|e| panic!("{e}"));
    // SAFETY: the context has two pairs, so each has a register of its own.
    let pushed = unsafe { sq.push_requests() };
    let at = |slot: u64| Remote {
        iova: theirs.iova + slot * 64,
        rkey: theirs.rkey,
    };
    let mut direct = Direct { sq, cq, to: at(0) };
    let mut verbs = Verbs {
        path: rig.path,
        qp: plain.0,
        cq: plain.1,
        to: at(1),
    };
    other.tell(b'c');
    other.hear(b'c');

    pin(side);
    let slot = |slot: usize| rig.word((slot * 64 + MESSAGE) / 8 - 1);
    let room = TURNS * ROUNDS;
    let empty = || Measured {
        rounds: Vec::with_capacity(room),
        posts: Vec::with_capacity(room),
    };
    let (mut by_direct, mut by_verbs) = (empty(), empty());
    let (mut direct_number, mut verbs_number) = (0, 0);
    let (clock, started) = (Instant::now(), now());
    for _ in 0..TURNS {
        turn(
            &mut direct,
            side,
            slot(0),
            &mut direct_number,
            &mut by_direct,
        );
        turn(&mut verbs, side, slot(1), &mut verbs_number, &mut by_verbs);
    }
    #[expect(clippy::cast_precision_loss, reason = "a rate")]
    let per_ns = (now() - started) as f64 / clock.elapsed().as_nanos() as f64;
    other.tell(b'z');
    other.hear(b'z');

    let direct_post = figures(&mut by_direct.posts, per_ns, 1.0);
    let verbs_post = figures(&mut by_verbs.posts, per_ns, 1.0);
    if side == Side::Left {
        let direct_way = figures(&mut by_direct.rounds, per_ns, 2.0);
        let verbs_way = figures(&mut by_verbs.rounds, per_ns, 2.0);
        eprintln!(
            "traffic: {device}: one way, {MESSAGE} bytes, mean/p50/p99/p99.9 ns: attached \
             {direct_way}, verbs {verbs_way}; {} rounds each, pushed: {pushed}",
            by_direct.rounds.len()
        );
    }
    eprintln!(
        "traffic: {side:?}: a post, mean/p50/p99/p99.9 ns: attached {direct_post}, verbs {verbs_post}"
    );
    let median = |posts: &[u64]| posts[posts.len() / 2];
    assert!(
        cfg!(debug_assertions) || median(&by_direct.posts) <= median(&by_verbs.posts),
        "the attached queue's post is the dearer one"
    );
}
