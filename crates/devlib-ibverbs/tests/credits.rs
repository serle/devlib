//! Remote-write credits between the two ports of a cabled pair: one side of it. The receiving
//! side posts receives that name no memory (`num_sge` 0) through `Completions::recv_credit`;
//! the writing side consumes them with `RDMA_WRITE_WITH_IMM`, its turns in the opposite order
//! to the credits. A pair consumes receives in the order they were posted, so the turn a
//! completion belongs to is its immediate word, never the credit it consumed.
//!
//! What it does to the device: on the one port it is given it creates a completion queue, a
//! queue pair and a registration, connects the pair to the peer process's, and writes or is
//! written. It changes no setting, and destroys what it made. The port comes from the
//! environment as in `traffic.rs` (`tests/traffic.sh devlib-ibverbs credits` starts both
//! sides); without it the test says so and passes.

#![cfg(feature = "test_hw")]

mod common;

use core::ffi::c_int;
use core::ptr::{self, NonNull};
use std::env;
use std::time::{Duration, Instant};

use common::errno;
use common::peer::{Peer, Side};
use devlib::lease::Leases;
use devlib::test_util::{Watch, absent};
use devlib_ibverbs::abi::{self, ibv_access_flags as access};
use devlib_ibverbs::{
    Completion, Completions, ConnectSpec, Cq, CqSpec, Mr, MrSpec, Pd, Qp, QpSpec, Range,
};
use worldports_host::observed;

/// The entries found by name.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:credits" = devlib::Version::node("IBVERBS_1.1")))]
struct Credits {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
    ibv_query_gid: _,
    ibv_alloc_pd: _,
    ibv_dealloc_pd: _,
    ibv_reg_mr: _,
    ibv_reg_mr_iova2: Option<_>,
    ibv_reg_dmabuf_mr: Option<_>,
    ibv_dereg_mr: _,
    ibv_create_cq: _,
    ibv_destroy_cq: _,
    ibv_create_qp: _,
    ibv_modify_qp: _,
    ibv_destroy_qp: _,
}

/// The data path, read from the open device.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
struct Ops {
    post_send: _,
    post_recv: _,
    poll_cq: _,
}

/// The TCP port the two sides meet on: not `traffic.rs`'s, so the two may run back to back.
const MEET: u16 = 47_213;
/// How long any one step may take before the test gives up.
const PATIENCE: Duration = Duration::from_secs(20);
/// The bytes one turn writes, at `TURN * turn` in the receiver's region.
const TURN: usize = 256;
/// The turns, in the order the writer takes them: the opposite of the credits' order.
const WRITES: [u32; 2] = [2, 1];

/// What one side tells the other before the pairs are connected.
fn hello(qp_num: u32, psn: u32, rkey: u32, base: u64, gid: [u8; 16]) -> [u8; 36] {
    let mut bytes = [0; 36];
    bytes[0..4].copy_from_slice(&qp_num.to_be_bytes());
    bytes[4..8].copy_from_slice(&psn.to_be_bytes());
    bytes[8..12].copy_from_slice(&rkey.to_be_bytes());
    bytes[12..20].copy_from_slice(&base.to_be_bytes());
    bytes[20..36].copy_from_slice(&gid);
    bytes
}

/// The peer's numbers from its hello: queue pair, PSN, rkey, base address, GID.
fn heard(bytes: [u8; 36]) -> (u32, u32, u32, u64, [u8; 16]) {
    let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
    let base = u64::from_be_bytes(bytes[12..20].try_into().expect("8 bytes"));
    let gid = bytes[20..36].try_into().expect("16 bytes");
    (word(0), word(4), word(8), base, gid)
}

/// The bytes of turn `turn`.
fn pattern(turn: u32) -> Vec<u8> {
    (0..TURN)
        .map(|i| i.to_le_bytes()[0] ^ turn.to_le_bytes()[0].wrapping_mul(0x3b))
        .collect()
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one side of one exchange, read top to bottom"
)]
fn writes_with_a_word_are_matched_to_their_turns_by_the_word_not_by_the_credit() {
    let var = |name: &str| env::var(format!("DEVLIB_PAIR_{name}")).ok();
    let (Some(side), Some(device), Some(gid), Some(own), Some(peer)) = (
        var("SIDE"),
        var("RDMA"),
        var("GID"),
        var("ADDR"),
        var("PEER_ADDR"),
    ) else {
        return absent("no port of a cabled pair is named: start both sides with tests/traffic.sh");
    };
    let side = match side.as_str() {
        "left" => Side::Left,
        "right" => Side::Right,
        other => panic!("DEVLIB_PAIR_SIDE is `left` or `right`, not `{other}`"),
    };
    let gid_index: u8 = gid.parse().expect("DEVLIB_PAIR_GID is a small number");
    // Left gives the credits and is written; right writes.
    let writes = side == Side::Right;

    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let verbs = Credits::resolve(&w).expect("libibverbs resolves");
    let pd = Pd::open(&verbs, &device).unwrap_or_else(|e| panic!("{device}: {e}"));
    let ctx = pd.device().context().as_ptr();
    // SAFETY: the context is open, and the table is used only while it is.
    let ops = unsafe { verbs.resolve_for::<Ops>(ctx) }.expect("a provider has every slot");
    let mut own_gid = abi::ibv_gid { raw: [0; 16] };
    // SAFETY: the context is open and `own_gid` is valid for the write.
    let asked = unsafe { verbs.ibv_query_gid(ctx, 1, c_int::from(gid_index), &raw mut own_gid) };
    assert_eq!(asked, 0, "ibv_query_gid: errno {}", errno());
    let region = vec![0_u64; 128].into_boxed_slice();
    let bytes = NonNull::from(&*region).cast::<u8>();
    let spec = MrSpec {
        pd: &pd,
        range: Range::Host {
            addr: bytes,
            len: 1024,
        },
        access: access::LOCAL_WRITE | access::REMOTE_WRITE,
        iova: None,
    };
    // SAFETY: `region` outlives the registration, deregistered below before it is dropped.
    let mr: Mr<_> = unsafe { Mr::register(&verbs, spec) }.expect("1024 bytes register");
    let cq = Cq::new(
        &verbs,
        CqSpec {
            device: pd.device(),
            cqe: 8,
            channel: None,
            comp_vector: 0,
            cq_context: ptr::null_mut(),
        },
    )
    .expect("a completion queue");
    // SAFETY: no pair names the queue yet; every request on it goes through `done` or is
    // polled below only on the writing side, which posts no credit.
    let done = unsafe { Completions::new(cq, Leases::<u32, 4, Completion>::new()) };
    let qp = Qp::new(
        &verbs,
        QpSpec {
            pd: &pd,
            send_cq: done.cq(),
            recv_cq: done.cq(),
            srq: None,
            cap: abi::ibv_qp_cap {
                max_send_wr: 4,
                max_recv_wr: 4,
                max_send_sge: 1,
                max_recv_sge: 1,
                max_inline_data: 0,
            },
            qp_type: abi::ibv_qp_type::RC,
            sq_sig_all: false,
            qp_context: ptr::null_mut(),
        },
    )
    .expect("a queue pair");

    let mut other = Peer::meet(side, &own, &peer, MEET, PATIENCE);
    // SAFETY: every bit pattern is 16 bytes.
    let gid = unsafe { own_gid.raw };
    let psn = 0x2000 + qp.qp_num() % 0x1000;
    let (peer_qp, peer_psn, peer_rkey, peer_base, peer_gid) =
        heard(other.swap(hello(qp.qp_num(), psn, mr.rkey(), mr.iova(), gid)));
    let spec = ConnectSpec {
        gid_index,
        peer_qp_num: peer_qp,
        peer_psn,
        peer_gid,
        psn,
        ..ConnectSpec::default()
    };
    qp.connect(&verbs, &spec)
        .unwrap_or_else(|e| panic!("{e}: {:?}", e.error()));

    if writes {
        other.hear(b'c');
        for turn in WRITES {
            let at = TURN * turn as usize;
            let from = pattern(turn);
            // The turn's range, inside the region.
            let to = bytes.as_ptr().wrapping_add(at);
            // SAFETY: the range is inside the region, which no request names yet.
            unsafe { ptr::copy_nonoverlapping(from.as_ptr(), to, TURN) };
            let mut sge = abi::ibv_sge {
                addr: mr.iova() + at as u64,
                length: u32::try_from(TURN).expect("a short turn"),
                lkey: mr.lkey(),
            };
            let mut wr = abi::ibv_send_wr {
                wr_id: u64::from(turn),
                sg_list: &raw mut sge,
                num_sge: 1,
                opcode: abi::ibv_wr_opcode::RDMA_WRITE_WITH_IMM,
                send_flags: abi::ibv_send_flags::SIGNALED.bits(),
                imm_data: turn.to_be(),
                ..Default::default()
            };
            wr.wr.rdma = abi::ibv_send_wr_rdma {
                remote_addr: peer_base + at as u64,
                rkey: peer_rkey,
            };
            let mut bad = ptr::null_mut();
            // SAFETY: the pair is live and of the table's device; the request is read during
            // the call, and its memory stays registered until the pair is destroyed.
            let posted = unsafe { ops.post_send(qp.as_ptr(), &raw mut wr, &raw mut bad) };
            assert_eq!(posted, 0, "post_send");
        }
        // The writes complete on the queue the owner holds, with no lease of its: read raw.
        let start = Instant::now();
        let mut sent = Vec::new();
        while sent.len() < WRITES.len() {
            let mut wc = abi::ibv_wc::default();
            // SAFETY: the queue is live and of the table's device, with room for one.
            let polled = unsafe { ops.poll_cq(done.cq().as_ptr(), 1, &raw mut wc) };
            assert!(polled >= 0, "poll_cq: {polled}");
            if polled == 1 {
                assert_eq!(wc.status, abi::ibv_wc_status::SUCCESS, "write {}", wc.wr_id);
                assert_eq!(wc.opcode, abi::ibv_wc_opcode::RDMA_WRITE);
                sent.push(wc.wr_id);
            }
            assert!(start.elapsed() < PATIENCE, "writes completed: {sent:?}");
        }
        assert_eq!(sent, [2, 1]);
        other.tell(b'w');
        other.hear(b'd');
    } else {
        // Two credits, for turns 1 and 2 in that order: they name no memory.
        for credit in [1, 2] {
            // SAFETY: `ops` was read for this device.
            unsafe { done.recv_credit(&ops, &qp, credit) }.expect("a credit is posted");
        }
        assert_eq!(done.outstanding(), 2);
        other.tell(b'c');
        let start = Instant::now();
        let mut came = Vec::new();
        while came.len() < 2 {
            // SAFETY: as above.
            unsafe { done.poll(&ops) }.expect("poll_cq");
            while let Some((credit, Completion { wc, .. })) = done.next() {
                assert_eq!(wc.status, abi::ibv_wc_status::SUCCESS, "credit {credit}");
                assert_eq!(wc.opcode, abi::ibv_wc_opcode::RECV_RDMA_WITH_IMM);
                assert_ne!(wc.wc_flags & abi::ibv_wc_flags::WITH_IMM.bits(), 0);
                assert_eq!(wc.byte_len as usize, TURN);
                came.push((credit, u32::from_be(wc.imm_data)));
            }
            assert!(start.elapsed() < PATIENCE, "credits consumed: {came:?}");
        }
        // The credits were consumed in the order they were posted; the turns, in the order
        // they were written.
        assert_eq!(came, [(1, 2), (2, 1)]);
        other.hear(b'w');
        for (_, turn) in &came {
            let at = TURN * *turn as usize;
            let mut got = vec![0; TURN];
            let from = bytes.as_ptr().wrapping_add(at);
            // SAFETY: the range is inside the region; the write into it has completed.
            unsafe { ptr::copy_nonoverlapping(from, got.as_mut_ptr(), TURN) };
            assert_eq!(got, pattern(*turn), "turn {turn}");
        }
        other.tell(b'd');
    }

    assert_eq!(done.destroy(qp).expect("the pair is destroyed"), 0);
    assert_eq!(done.outstanding(), 0);
    drop(done);
    mr.deregister().expect("nothing names the registration");
    drop(region);
    let count = |entry: &str| watch.of(&format!("ibverbs.{entry}"));
    if writes {
        assert_eq!(count("post_send").succeeded, 2);
    } else {
        assert_eq!(count("post_recv").succeeded, 2);
    }
    assert_eq!(watch.refused(), 0);
    eprintln!(
        "credits: {side:?} on {device}: two writes with a word, turns {WRITES:?}, consumed \
         credits 1 then 2; each turn matched by its word"
    );
}
