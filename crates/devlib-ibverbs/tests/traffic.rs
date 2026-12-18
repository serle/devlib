//! Real RDMA traffic between the two ports of a cabled pair: one side of it. The same binary
//! runs twice at once, once per port, and the two processes meet over TCP.
//!
//! What it does to the device: on the one port it is given it creates a channel, a completion
//! queue, a queue pair and a registration, connects the pair to the peer process's, and then
//! sends and receives messages, writes and reads the peer's memory, and sleeps on the channel
//! until a completion wakes it. It changes no setting of a device, a port or a driver, and
//! destroys what it made.
//!
//! The port comes from the environment, set by whatever places each process where its port is
//! reachable (`tests/traffic.sh` starts both sides):
//!
//! | variable | holds |
//! |---|---|
//! | `DEVLIB_PAIR_SIDE` | `left` (listens) or `right` (connects) |
//! | `DEVLIB_PAIR_RDMA` | the RDMA device's name |
//! | `DEVLIB_PAIR_GID` | the index of the port's RoCE v2 GID |
//! | `DEVLIB_PAIR_ADDR`, `DEVLIB_PAIR_PEER_ADDR` | the port's IP address and the peer's |
//!
//! Without them the test says so and passes.

#![cfg(feature = "test_hw")]

mod common;

use core::ffi::{c_int, c_void};
use core::ptr::{self, NonNull};
use std::os::fd::{AsFd, AsRawFd};
use std::time::{Duration, Instant};

use common::peer::{Peer, Side};
use common::{errno, readable};
use devlib::test_util::{Watch, absent};
use devlib_ibverbs::abi::{self, ibv_access_flags as access, ibv_qp_attr_mask as mask};
use devlib_ibverbs::{CompChannel, ConnectSpec, Cq, CqSpec, Mr, MrSpec, Pd, Qp, QpSpec, Range};
use worldports::World;
use worldports_host::observed;

/// The entries found by name.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:traffic" = devlib::Version::node("IBVERBS_1.1")))]
struct Traffic {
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
    ibv_create_comp_channel: _,
    ibv_destroy_comp_channel: _,
    ibv_create_cq: _,
    ibv_destroy_cq: _,
    ibv_get_cq_event: _,
    ibv_ack_cq_events: _,
    ibv_create_qp: _,
    ibv_modify_qp: _,
    ibv_query_qp: _,
    ibv_destroy_qp: _,
}

/// The data path, read from the open device.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
struct Ops {
    post_send: _,
    post_recv: _,
    poll_cq: _,
    req_notify_cq: _,
}

type Bound<W> = devlib_ibverbs::Bound<W, &'static Traffic>;
type Path<W> = devlib_ibverbs::Bound<W, Ops>;

/// The TCP port the two sides meet on.
const MEET: u16 = 47_211;
/// How long any one step may take before the test gives up.
const PATIENCE: Duration = Duration::from_secs(20);
/// How many messages go each way in the exchange, and how long each is.
const ROUNDS: u32 = 200;
const MESSAGE: usize = 64;
/// How many bytes one RDMA write and one RDMA read move.
const WINDOW: usize = 2048;

// Where each part lies in the one registered region of 8192 bytes.
const SEND_AT: usize = 0;
const RECV_AT: usize = 1024;
const WINDOW_AT: usize = 2048;
const SCRATCH_AT: usize = 4096;

/// The request numbers a completion is told apart by.
const SENT: u64 = 1;
const RECEIVED: u64 = 2;
const MOVED: u64 = 3;

/// What one side tells the other before the queue pairs are connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hello {
    qp_num: u32,
    psn: u32,
    rkey: u32,
    window: u64,
    gid: [u8; 16],
}

impl Hello {
    fn to_bytes(self) -> [u8; 36] {
        let mut bytes = [0; 36];
        bytes[0..4].copy_from_slice(&self.qp_num.to_be_bytes());
        bytes[4..8].copy_from_slice(&self.psn.to_be_bytes());
        bytes[8..12].copy_from_slice(&self.rkey.to_be_bytes());
        bytes[12..20].copy_from_slice(&self.window.to_be_bytes());
        bytes[20..36].copy_from_slice(&self.gid);
        bytes
    }

    fn from_bytes(bytes: [u8; 36]) -> Self {
        let word = |at: usize| {
            u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let mut gid = [0; 16];
        gid.copy_from_slice(&bytes[20..36]);
        Self {
            qp_num: word(0),
            psn: word(4),
            rkey: word(8),
            window: (u64::from(word(12)) << 32) | u64::from(word(16)),
            gid,
        }
    }
}

/// One side's end of the connection: the data path, the queue and the pair, and the one
/// registered region with its key.
struct End<'a, W: World> {
    verbs: &'a Bound<W>,
    ops: Path<W>,
    channel: &'a CompChannel<W>,
    cq: &'a Cq<W>,
    qp: &'a Qp<W>,
    /// The region's first byte: the card writes it, so it is reached by raw pointer only.
    bytes: *mut u8,
    lkey: u32,
    /// How often the queue was polled, and how often it had nothing.
    polls: (u64, u64),
}

impl<W: World> End<'_, W> {
    /// Copies `from` into the region at `at`.
    fn fill(&self, at: usize, from: &[u8]) {
        assert!(at + from.len() <= 8192);
        // SAFETY: `at` is inside the region.
        let to = unsafe { self.bytes.add(at) };
        // SAFETY: the range is inside the region, which this side owns; no request that
        // writes it is outstanding when a test fills it.
        unsafe { ptr::copy_nonoverlapping(from.as_ptr(), to, from.len()) };
    }

    /// The region's bytes from `at`.
    fn read(&self, at: usize, len: usize) -> Vec<u8> {
        assert!(at + len <= 8192);
        let mut bytes = vec![0; len];
        // SAFETY: `at` is inside the region.
        let from = unsafe { self.bytes.add(at) };
        // SAFETY: the range is inside the region; the request that wrote it has completed.
        unsafe { ptr::copy_nonoverlapping(from, bytes.as_mut_ptr(), len) };
        bytes
    }

    fn sge(&self, at: usize, len: usize) -> abi::ibv_sge {
        let length = u32::try_from(len).expect("a short piece");
        abi::ibv_sge {
            addr: self.bytes.addr() as u64 + at as u64,
            length,
            lkey: self.lkey,
        }
    }

    /// Posts one receive request for a message of up to 1024 bytes.
    fn expect_message(&self) {
        let mut sge = self.sge(RECV_AT, 1024);
        let mut wr = abi::ibv_recv_wr {
            wr_id: RECEIVED,
            next: ptr::null_mut(),
            sg_list: &raw mut sge,
            num_sge: 1,
        };
        let mut bad = ptr::null_mut();
        // SAFETY: the pair is live and of the table's device; the request is read during
        // the call, and its memory stays registered until the pair is destroyed.
        let posted = unsafe {
            self.ops
                .post_recv(self.qp.as_ptr(), &raw mut wr, &raw mut bad)
        };
        assert_eq!(posted, 0, "post_recv");
    }

    /// Posts one send request: a message from the send buffer, or a write to or a read from
    /// the peer's memory through the scratch area.
    fn post(&self, opcode: abi::ibv_wr_opcode, len: usize, remote: Option<(u64, u32)>) {
        let (wr_id, at) = if remote.is_some() {
            (MOVED, SCRATCH_AT)
        } else {
            (SENT, SEND_AT)
        };
        let mut sge = self.sge(at, len);
        let mut wr = abi::ibv_send_wr {
            wr_id,
            sg_list: &raw mut sge,
            num_sge: 1,
            opcode,
            send_flags: abi::ibv_send_flags::SIGNALED.bits(),
            ..Default::default()
        };
        if let Some((remote_addr, rkey)) = remote {
            wr.wr.rdma = abi::ibv_send_wr_rdma { remote_addr, rkey };
        }
        let mut bad = ptr::null_mut();
        // SAFETY: as `expect_message`.
        let posted = unsafe {
            self.ops
                .post_send(self.qp.as_ptr(), &raw mut wr, &raw mut bad)
        };
        assert_eq!(posted, 0, "post_send");
    }

    /// Polls once: the completion, where the queue has one.
    fn poll(&mut self) -> Option<abi::ibv_wc> {
        let mut wc = abi::ibv_wc::default();
        // SAFETY: the queue is live and of the table's device, and `wc` has room for one.
        let polled = unsafe { self.ops.poll_cq(self.cq.as_ptr(), 1, &raw mut wc) };
        assert!(polled >= 0, "poll_cq: {polled}");
        self.polls.0 += 1;
        if polled == 0 {
            self.polls.1 += 1;
            return None;
        }
        assert_eq!(
            wc.status,
            abi::ibv_wc_status::SUCCESS,
            "request {}",
            wc.wr_id
        );
        assert_eq!(wc.qp_num, self.qp.qp_num());
        Some(wc)
    }

    /// Polls until every request of `wanted` has completed, in whatever order.
    fn complete(&mut self, wanted: &[u64]) -> Vec<abi::ibv_wc> {
        let start = Instant::now();
        let mut left = wanted.to_vec();
        let mut done = Vec::new();
        while !left.is_empty() {
            let Some(wc) = self.poll() else {
                assert!(start.elapsed() < PATIENCE, "no completion of {left:?}");
                continue;
            };
            let at = left.iter().position(|id| *id == wc.wr_id);
            left.swap_remove(
                at.unwrap_or_else(|| panic!("an unasked completion: request {}", wc.wr_id)),
            );
            done.push(wc);
        }
        done
    }

    /// Sleeps on the channel until a completion of `wanted` arrives, and answers how many
    /// events it took. `armed` runs once the queue is asked for its event, and is what makes
    /// the other side act.
    fn sleep_until(&mut self, wanted: u64, armed: impl FnOnce()) -> u32 {
        let mut armed = Some(armed);
        let mut events = 0;
        loop {
            // SAFETY: the queue is live and of the table's device.
            let asked = unsafe { self.ops.req_notify_cq(self.cq.as_ptr(), 0) };
            assert_eq!(asked, 0, "req_notify_cq");
            // A completion that arrived before the queue was asked raises no event.
            if let Some(wc) = self.poll() {
                assert_eq!(wc.wr_id, wanted);
                return events;
            }
            if let Some(armed) = armed.take() {
                armed();
            }
            let fd = self.channel.as_fd().as_raw_fd();
            assert!(readable(fd, 20_000), "no event on the channel");
            let (mut of, mut word) = (ptr::null_mut(), ptr::null_mut::<c_void>());
            // SAFETY: the channel is live and both out arguments are valid for a write.
            let got = unsafe {
                self.verbs
                    .ibv_get_cq_event(self.channel.as_ptr(), &raw mut of, &raw mut word)
            };
            assert_eq!(got, 0, "ibv_get_cq_event: errno {}", errno());
            // SAFETY: the event names the live queue, which was answered this one event.
            unsafe { self.verbs.ibv_ack_cq_events(of, 1) };
            assert_eq!(of, self.cq.as_ptr());
            events += 1;
            // A provider may raise an event for an empty queue: then ask again.
            if let Some(wc) = self.poll() {
                assert_eq!(wc.wr_id, wanted);
                return events;
            }
            assert!(events < 8, "events without a completion");
        }
    }
}

/// The message of round `i` from `side`.
fn message(side: Side, i: u32) -> [u8; MESSAGE] {
    let mut bytes = [side as u8 ^ 0x5a; MESSAGE];
    bytes[..4].copy_from_slice(&i.to_be_bytes());
    for (at, byte) in bytes.iter_mut().enumerate().skip(4) {
        *byte = byte
            .wrapping_add(at.to_le_bytes()[0])
            .wrapping_add(i.to_le_bytes()[0]);
    }
    bytes
}

/// A pattern of `WINDOW` bytes that says who wrote it.
fn pattern(tag: u8) -> Vec<u8> {
    (0..WINDOW)
        .map(|i| {
            let [low, high, ..] = i.to_le_bytes();
            tag ^ low ^ high
        })
        .collect()
}

/// Moves the pair from reset to ready to send, toward the peer's.
fn connect<W: World>(verbs: &Bound<W>, qp: &Qp<W>, gid_index: u8, own: Hello, peer: Hello) {
    let spec = ConnectSpec {
        gid_index,
        peer_qp_num: peer.qp_num,
        peer_psn: peer.psn,
        peer_gid: peer.gid,
        psn: own.psn,
        ..ConnectSpec::default()
    };
    qp.connect(verbs, &spec)
        .unwrap_or_else(|e| panic!("{e}: {:?}", e.error()));
    let mut now = abi::ibv_qp_attr::default();
    let mut with = abi::ibv_qp_init_attr::default();
    let which = (mask::STATE | mask::DEST_QPN).bits().cast_signed();
    // SAFETY: the pair is live and both structures are valid for the write.
    let asked = unsafe { verbs.ibv_query_qp(qp.as_ptr(), &raw mut now, which, &raw mut with) };
    assert_eq!(asked, 0, "ibv_query_qp");
    assert_eq!(
        (now.qp_state, now.dest_qp_num),
        (abi::ibv_qp_state::RTS, peer.qp_num)
    );
}

/// The exchange: `ROUNDS` messages each way, one at a time. Left sends first; each side
/// checks every byte it receives. Answers how long the rounds took.
fn exchange<W: World>(end: &mut End<'_, W>, side: Side) -> Duration {
    let other = if side == Side::Left {
        Side::Right
    } else {
        Side::Left
    };
    let start = Instant::now();
    for i in 0..ROUNDS {
        if side == Side::Left {
            // The reply's receive is posted before the message that asks for it.
            end.expect_message();
            end.fill(SEND_AT, &message(side, i));
            end.post(abi::ibv_wr_opcode::SEND, MESSAGE, None);
            let done = end.complete(&[SENT, RECEIVED]);
            let received = done
                .iter()
                .find(|wc| wc.wr_id == RECEIVED)
                .expect("asked for");
            assert_eq!(received.byte_len as usize, MESSAGE);
            assert_eq!(received.opcode, abi::ibv_wc_opcode::RECV);
            assert_eq!(end.read(RECV_AT, MESSAGE), message(other, i), "reply {i}");
        } else {
            let received = end.complete(&[RECEIVED])[0];
            assert_eq!(received.byte_len as usize, MESSAGE);
            assert_eq!(received.opcode, abi::ibv_wc_opcode::RECV);
            assert_eq!(end.read(RECV_AT, MESSAGE), message(other, i), "message {i}");
            // The next message's receive is posted before the reply that lets it be sent.
            if i + 1 < ROUNDS {
                end.expect_message();
            }
            end.fill(SEND_AT, &message(side, i));
            end.post(abi::ibv_wr_opcode::SEND, MESSAGE, None);
            assert_eq!(end.complete(&[SENT])[0].opcode, abi::ibv_wc_opcode::SEND);
        }
    }
    start.elapsed()
}

/// One side writes the other's memory and reads it back changed; the other checks what was
/// written and puts there what is to be read. `asks` says which side this is.
fn memory<W: World>(end: &mut End<'_, W>, peer: &mut Peer, theirs: Hello, asks: bool) {
    let (written, answer) = (pattern(0xA5), pattern(0x3C));
    if asks {
        end.fill(SCRATCH_AT, &written);
        end.post(
            abi::ibv_wr_opcode::RDMA_WRITE,
            WINDOW,
            Some((theirs.window, theirs.rkey)),
        );
        assert_eq!(
            end.complete(&[MOVED])[0].opcode,
            abi::ibv_wc_opcode::RDMA_WRITE
        );
        peer.tell(b'w');
        peer.hear(b'r');
        end.fill(SCRATCH_AT, &pattern(0));
        end.post(
            abi::ibv_wr_opcode::RDMA_READ,
            WINDOW,
            Some((theirs.window, theirs.rkey)),
        );
        assert_eq!(
            end.complete(&[MOVED])[0].opcode,
            abi::ibv_wc_opcode::RDMA_READ
        );
        assert_eq!(
            end.read(SCRATCH_AT, WINDOW),
            answer,
            "what the peer put there to be read"
        );
        peer.tell(b'd');
    } else {
        peer.hear(b'w');
        assert_eq!(end.read(WINDOW_AT, WINDOW), written, "what the peer wrote");
        end.fill(WINDOW_AT, &answer);
        peer.tell(b'r');
        peer.hear(b'd');
        // Nothing of the peer's requests completes here: the card served them alone.
        assert!(end.poll().is_none());
    }
}

/// One side sleeps on its channel until the message the other then sends arrives. Answers
/// the events the sleeper took.
fn wakeup<W: World>(end: &mut End<'_, W>, peer: &mut Peer, side: Side, sleeps: bool) -> u32 {
    if sleeps {
        end.expect_message();
        let events = end.sleep_until(RECEIVED, || peer.tell(b'a'));
        assert_eq!(end.read(RECV_AT, MESSAGE), message(other(side), ROUNDS));
        assert!(events >= 1, "the completion arrived by an event");
        peer.tell(b'k');
        events
    } else {
        peer.hear(b'a');
        end.fill(SEND_AT, &message(side, ROUNDS));
        end.post(abi::ibv_wr_opcode::SEND, MESSAGE, None);
        end.complete(&[SENT]);
        peer.hear(b'k');
        0
    }
}

fn other(side: Side) -> Side {
    if side == Side::Left {
        Side::Right
    } else {
        Side::Left
    }
}

#[test]
fn two_ports_of_a_pair_exchange_messages_and_reach_each_others_memory() {
    let var = |name: &str| std::env::var(format!("DEVLIB_PAIR_{name}")).ok();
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

    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let verbs = Traffic::resolve(&w).expect("libibverbs resolves");
    let pd = Pd::open(&verbs, &device).unwrap_or_else(|e| panic!("{device}: {e}"));
    let ctx = pd.device().context().as_ptr();
    // SAFETY: the context is open, and the table is used only while it is.
    let ops = unsafe { verbs.resolve_for::<Ops>(ctx) }.expect("a provider has every slot");
    let mut own_gid = abi::ibv_gid { raw: [0; 16] };
    // SAFETY: the context is open and `own_gid` is valid for the write.
    let asked = unsafe { verbs.ibv_query_gid(ctx, 1, c_int::from(gid_index), &raw mut own_gid) };
    assert_eq!(asked, 0, "ibv_query_gid: errno {}", errno());
    let region = vec![0_u64; 1024].into_boxed_slice();
    let spec = MrSpec {
        pd: &pd,
        range: Range::Host {
            addr: NonNull::from(&*region).cast(),
            len: 8192,
        },
        access: access::LOCAL_WRITE | access::REMOTE_WRITE | access::REMOTE_READ,
        iova: None,
    };
    // SAFETY: `region` outlives the registration, deregistered below before it is dropped.
    let mr: Mr<_> = unsafe { Mr::register(&verbs, spec) }.expect("8192 bytes register");
    let channel = CompChannel::new(&verbs, pd.device()).expect("a channel");
    let spec = CqSpec {
        device: pd.device(),
        cqe: 16,
        channel: Some(&channel),
        comp_vector: 0,
        cq_context: ptr::null_mut(),
    };
    let cq = Cq::new(&verbs, spec).expect("a completion queue");
    let spec = QpSpec {
        pd: &pd,
        send_cq: &cq,
        recv_cq: &cq,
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
    };
    let qp = Qp::new(&verbs, spec).expect("a queue pair");

    // SAFETY: the registration is live.
    let bytes = unsafe { mr.as_ptr().read() }.addr.cast::<u8>();
    let mut end = End {
        verbs: &verbs,
        ops,
        channel: &channel,
        cq: &cq,
        qp: &qp,
        bytes,
        lkey: mr.lkey(),
        polls: (0, 0),
    };
    let mut peer_process = Peer::meet(side, &own, &peer, MEET, PATIENCE);
    // SAFETY: every bit pattern is 16 bytes.
    let gid = unsafe { own_gid.raw };
    let mine = Hello {
        qp_num: qp.qp_num(),
        psn: 0x1000 + qp.qp_num() % 0x1000,
        rkey: mr.rkey(),
        window: mr.iova() + WINDOW_AT as u64,
        gid,
    };
    let theirs = Hello::from_bytes(peer_process.swap(mine.to_bytes()));
    connect(&verbs, &qp, gid_index, mine, theirs);
    // Right's first receive is posted before left may send.
    if side == Side::Right {
        end.expect_message();
    }
    peer_process.tell(b'c');
    peer_process.hear(b'c');

    let took = exchange(&mut end, side);
    // Each side in turn writes and reads the other's memory, then sleeps for a message.
    memory(&mut end, &mut peer_process, theirs, side == Side::Left);
    memory(&mut end, &mut peer_process, theirs, side == Side::Right);
    let slept = wakeup(&mut end, &mut peer_process, side, side == Side::Right)
        + wakeup(&mut end, &mut peer_process, side, side == Side::Left);
    peer_process.tell(b'z');
    peer_process.hear(b'z');
    let polls = end.polls;
    assert!(end.poll().is_none(), "every request was accounted for");

    drop(qp);
    drop(cq);
    drop(channel);
    mr.deregister().expect("nothing names the registration");
    assert_eq!(region.len(), 1024);
    drop(region);
    let count = |entry: &str| watch.of(&format!("ibverbs.{entry}"));
    // Per side: a send per round, one more for the wakeup, a write and a read.
    let (sends, receives) = (u64::from(ROUNDS) + 3, u64::from(ROUNDS) + 1);
    assert_eq!(u64::from(count("post_send").succeeded), sends);
    assert_eq!(u64::from(count("post_recv").succeeded), receives);
    assert_eq!(u64::from(count("poll_cq").entered), polls.0 + 1);
    assert_eq!(count("ibv_get_cq_event").succeeded, slept);
    assert_eq!(count("ibv_ack_cq_events").entered, slept);
    assert_eq!(count("ibv_modify_qp").succeeded, 3);
    for (made, unmade) in [
        ("ibv_create_qp", "ibv_destroy_qp"),
        ("ibv_create_cq", "ibv_destroy_cq"),
        ("ibv_create_comp_channel", "ibv_destroy_comp_channel"),
        ("ibv_reg_mr", "ibv_dereg_mr"),
    ] {
        assert_eq!(
            (count(made).succeeded, count(unmade).succeeded),
            (1, 1),
            "{made}"
        );
    }
    assert_eq!(watch.refused(), 0);
    let round = took.as_micros() / u128::from(ROUNDS);
    eprintln!(
        "traffic: {side:?} on {device} (gid {gid_index}, qp {} to {}): {ROUNDS} messages of \
         {MESSAGE} bytes each way in {} ms ({round} us a round), {WINDOW} bytes written to and \
         {WINDOW} read from the peer's memory and as many served, woken by the channel after \
         {slept} event(s); {sends} sends, {receives} receives, {} polls of which {} empty",
        mine.qp_num,
        theirs.qp_num,
        took.as_millis(),
        polls.0 + 1,
        polls.1 + 1,
    );
}
