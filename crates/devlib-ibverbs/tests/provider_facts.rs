//! Each of the provider's facts (`Provider::facts`) against the card in the machine: two queue
//! pairs on one port, whose traffic turns round inside the card.
//!
//! What it does to the device: on the one port it is given it makes queue pairs, queues and
//! registrations, sends a few writes, and destroys what it made. It changes no setting. The
//! port is `DEVLIB_FACTS_DEVICE` with the GID index `DEVLIB_FACTS_GID`, run where the port's
//! own address is routed; without them the test says so and passes.

#![cfg(feature = "test_hw")]

use core::ffi::c_int;
use core::ptr::{self, NonNull};
use std::collections::BTreeSet;
use std::env;
use std::thread;
use std::time::{Duration, Instant};

use devlib::test_util::absent;
use devlib_ibverbs::abi::{self, ibv_qp_state, ibv_wc_status, ibv_wr_opcode};
use devlib_ibverbs::{
    AsyncEvent, Concerns, ConnectSpec, Cq, CqSpec, Facts, Mr, MrSpec, Pd, Qp, QpSpec, Range,
    post_send,
};
use worldports::{Call as _, World};
use worldports_host::Host;

/// The entries found by name.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:facts" = devlib::Version::node("IBVERBS_1.1")))]
struct Names {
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
    ibv_query_qp: _,
    ibv_destroy_qp: _,
    ibv_get_async_event: _,
    ibv_ack_async_event: _,
}

/// The data path and the facts, read from the open device.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
struct Ops {
    post_send: _,
    poll_cq: _,
    query_device_ex: _,
}

type Verbs<W> = devlib_ibverbs::Bound<W, &'static Names>;

/// How far outside the samples a time may be, as a fraction of them: the host's delay in
/// polling, and the card's own timer.
const SLACK: u32 = 4;
/// No request takes longer than this.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long a request that never completes is watched.
const QUIET: Duration = Duration::from_millis(300);

/// One port, with a queue each test's pairs complete on.
struct Port<W: World> {
    verbs: Verbs<W>,
    ops: devlib_ibverbs::Bound<W, Ops>,
    cq: Cq<W>,
    pd: Pd<W>,
    gid_index: u8,
    gid: [u8; 16],
}

impl<W: World> Port<W> {
    fn open(w: &W, device: &str, gid_index: u8) -> Self {
        let verbs = Names::resolve(w).expect("libibverbs resolves");
        let pd = Pd::open(&verbs, device).unwrap_or_else(|e| panic!("{device}: {e}"));
        let ctx = pd.device().context().as_ptr();
        // SAFETY: the context is open, and the table is used only while `pd` holds it.
        let ops = unsafe { verbs.resolve_for::<Ops>(ctx) }.expect("the provider's functions");
        let mut gid = abi::ibv_gid { raw: [0; 16] };
        // SAFETY: the context is open and `gid` is valid for the write.
        let asked = unsafe { verbs.ibv_query_gid(ctx, 1, c_int::from(gid_index), &raw mut gid) };
        assert_eq!(asked, 0, "ibv_query_gid");
        let spec = CqSpec {
            device: pd.device(),
            cqe: 16,
            channel: None,
            comp_vector: 0,
            cq_context: ptr::null_mut(),
        };
        let cq = Cq::new(&verbs, spec).expect("a completion queue");
        // SAFETY: every bit pattern is 16 bytes.
        let gid = unsafe { gid.raw };
        Self {
            verbs,
            ops,
            cq,
            pd,
            gid_index,
            gid,
        }
    }

    /// Two pairs connected to each other, each as `spec` says.
    fn pairs(&self, spec: ConnectSpec) -> [Qp<W>; 2] {
        let pair = || {
            let spec = QpSpec {
                pd: &self.pd,
                send_cq: &self.cq,
                recv_cq: &self.cq,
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
            Qp::new(&self.verbs, spec).expect("a queue pair")
        };
        let pairs = [pair(), pair()];
        for [from, to] in [[0, 1], [1, 0]] {
            let spec = ConnectSpec {
                gid_index: self.gid_index,
                peer_gid: self.gid,
                peer_qp_num: pairs[to].qp_num(),
                ..spec
            };
            pairs[from]
                .connect(&self.verbs, &spec)
                .unwrap_or_else(|e| panic!("{e}: {}", e.error()));
        }
        while self.event().is_some() {}
        pairs
    }

    /// The device's next event, if one waits.
    fn event(&self) -> Option<AsyncEvent> {
        let device = self.pd.device();
        device
            .next_async_event(&self.verbs)
            .expect("the events read")
    }

    /// Posts one signalled request of no bytes.
    fn post(&self, qp: &Qp<W>, opcode: ibv_wr_opcode) {
        let mut wr = abi::ibv_send_wr {
            opcode,
            send_flags: abi::ibv_send_flags::SIGNALED.bits(),
            ..Default::default()
        };
        let mut bad = ptr::null_mut();
        // SAFETY: the pair is live, and the request names no memory.
        let code = unsafe { self.ops.post_send(qp.as_ptr(), &raw mut wr, &raw mut bad) };
        assert_eq!(code, 0, "{}", post_send::ENTRY);
    }

    /// The next completion, waited for at most `within`.
    fn completion(&self, within: Duration) -> Option<(ibv_wc_status, u32)> {
        let start = Instant::now();
        loop {
            let mut wc = abi::ibv_wc::default();
            // SAFETY: the queue is live and `wc` is valid for one record.
            let got = unsafe { self.ops.poll_cq(self.cq.as_ptr(), 1, &raw mut wc) };
            assert!(got >= 0, "poll_cq: {got}");
            if got == 1 {
                return Some((wc.status, wc.vendor_err));
            }
            if start.elapsed() > within {
                return None;
            }
        }
    }

    /// Posts one request of no bytes and times its completion.
    fn run(&self, qp: &Qp<W>, opcode: ibv_wr_opcode) -> ((ibv_wc_status, u32), Duration) {
        let start = Instant::now();
        self.post(qp, opcode);
        let ended = self.completion(PATIENCE).expect("a completion");
        (ended, start.elapsed())
    }

    /// Asks the library for the state of `qp`.
    fn state(&self, qp: &Qp<W>) -> ibv_qp_state {
        let mut now = abi::ibv_qp_attr::default();
        let mut with = abi::ibv_qp_init_attr::default();
        let which = abi::ibv_qp_attr_mask::STATE.bits().cast_signed();
        let (at, with) = (&raw mut now, &raw mut with);
        // SAFETY: the pair is live and both structures are valid for the write.
        let asked = unsafe { self.verbs.ibv_query_qp(qp.as_ptr(), at, which, with) };
        assert_eq!(asked, 0, "ibv_query_qp");
        now.qp_state
    }
}

/// Whether `took` is where the samples were, give or take.
fn near(took: Duration, (least, most): (Duration, Duration)) -> bool {
    (least - least / SLACK..=most + most / SLACK).contains(&took)
}

#[test]
fn the_card_behaves_as_its_facts_say() {
    let var = |name: &str| env::var(format!("DEVLIB_FACTS_{name}")).ok();
    let (Some(device), Some(gid)) = (var("DEVICE"), var("GID")) else {
        return absent("no port is named in DEVLIB_FACTS_DEVICE and DEVLIB_FACTS_GID");
    };
    let gid = gid.parse().expect("DEVLIB_FACTS_GID is a small number");
    let port = Port::open(&Host, &device, gid);
    // SAFETY: the functions were read for this device.
    let is = unsafe { Facts::of(&port.ops, port.pd.device()) }.expect("the device's facts");
    let facts = is.provider.facts().expect("a provider with facts");
    let write = ibv_wr_opcode::RDMA_WRITE;
    let flushed = ibv_wc_status::WR_FLUSH_ERR;

    for point in facts.dead_peer {
        let spec = ConnectSpec {
            timeout: point.timeout,
            retry_cnt: point.retry_cnt,
            ..ConnectSpec::default()
        };
        // Whether the library is asked for the state before the later send, not after it.
        for asked_first in [true, false] {
            let [qp, dead] = port.pairs(spec);
            dead.destroy().expect("the peer goes");
            let ((status, _), took) = port.run(&qp, write);
            println!("{device}: dead peer at {point:?}: {took:?}");
            assert_eq!(status, ibv_wc_status::RETRY_EXC_ERR);
            assert!(near(took, (point.least, point.most)), "{took:?}");
            thread::sleep(QUIET);
            let event = port.event().map(|e| (e.kind, e.concerns));
            let ours = Concerns::Qp(qp.as_ptr());
            assert_eq!(event, facts.dead_peer_event.map(|kind| (kind, ours)));
            if asked_first {
                assert_eq!(port.state(&qp), ibv_qp_state::ERR);
            }
            port.post(&qp, write);
            let late = port.completion(QUIET).map(|(status, _)| status);
            let completes = asked_first || facts.flushes_after_error;
            assert_eq!(late, completes.then_some(flushed), "asked: {asked_first}");
            if !completes {
                // Asking afterwards brings back neither that send nor the next.
                assert_eq!(port.state(&qp), ibv_qp_state::ERR);
                port.post(&qp, write);
                assert_eq!(port.completion(QUIET), None);
            }
        }
    }

    for _ in 0..5 {
        let [qp, _peer] = port.pairs(ConnectSpec {
            rnr_retry: 3,
            ..ConnectSpec::default()
        });
        let (seen, took) = port.run(&qp, ibv_wr_opcode::SEND);
        println!("{device}: no receive, 3 retries: {seen:x?} in {took:?}");
        assert_eq!(seen, facts.no_receive);
        assert!(near(took, facts.no_receive_took), "{took:?}");
    }

    let [qp, peer] = port.pairs(ConnectSpec {
        access: abi::ibv_access_flags::REMOTE_READ,
        ..ConnectSpec::default()
    });
    let ((status, _), _) = port.run(&qp, write);
    let want = if facts.checks_pair_access {
        (ibv_wc_status::REM_INV_REQ_ERR, ibv_qp_state::ERR)
    } else {
        (ibv_wc_status::SUCCESS, ibv_qp_state::RTS)
    };
    assert_eq!((status, port.state(&peer)), want, "a write not granted");

    let reused = reused_keys(&port);
    println!("{device}: {reused} of 100 registrations had an earlier one's key");
    assert_eq!(reused > 0, facts.reuses_keys);
}

/// How many of 100 registrations, each made after the one before it was deregistered, were
/// given a key an earlier one had.
fn reused_keys<W: World>(port: &Port<W>) -> usize {
    let bytes = vec![0_u64; 512].into_boxed_slice();
    let spec = MrSpec {
        pd: &port.pd,
        range: Range::Host {
            addr: NonNull::from(&*bytes).cast(),
            len: 4096,
        },
        access: abi::ibv_access_flags::LOCAL_WRITE | abi::ibv_access_flags::REMOTE_WRITE,
        iova: None,
    };
    let mut seen = BTreeSet::new();
    (0..100)
        .filter(|_| {
            // SAFETY: `bytes` outlives the registration, which goes just below.
            let mr: Mr<_> = unsafe { Mr::register(&port.verbs, spec) }.expect("4 KiB register");
            let key = mr.rkey();
            mr.deregister().expect("nothing names it");
            !seen.insert(key)
        })
        .count()
}
