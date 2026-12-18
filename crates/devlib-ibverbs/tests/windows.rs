//! A type 2 memory window between the two ports of a cabled pair: one side of it. Left
//! allocates a window, binds it to a range of its region (`Completions::post_bind`), and gives
//! the key to right, which writes through it and invalidates it with its next send
//! (`SEND_WITH_INV`): left's receive names the key. Left binds the window again under the same
//! key (the card accepts that: the tag is the program's to count), right writes again, left
//! invalidates it itself (`Completions::post_invalidate`), and right's write through the stale
//! key fails with `REM_ACCESS_ERR`.
//!
//! What it does to the device: on the one port it is given it creates a completion queue, a
//! queue pair, a registration and (left) a window, connects the pair to the peer process's,
//! and writes or is written. It changes no setting, and destroys what it made. The port comes
//! from the environment as in `traffic.rs` (`tests/traffic.sh devlib-ibverbs windows` starts
//! both sides); without it the test says so and passes.

#![cfg(feature = "test_hw")]

mod common;

use core::ffi::c_int;
use core::ptr::{self, NonNull};
use std::env;
use std::time::{Duration, Instant};

use common::errno;
use common::peer::{Peer, Side};
use devlib::lease::{Leases, SubmitError};
use devlib::test_util::{Watch, absent};
use devlib_ibverbs::abi::{self, ibv_access_flags as access};
use devlib_ibverbs::{
    Completion, Completions, ConnectSpec, Cq, CqSpec, Mr, MrSpec, Mw, Pd, Qp, QpSpec, Range,
    Windowed, inc_rkey,
};
use worldports::{Booked, World};
use worldports_host::observed;

/// The entries found by name.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:windows" = devlib::Version::node("IBVERBS_1.1")))]
struct Windows {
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
    alloc_mw: _,
    dealloc_mw: _,
}

/// The TCP port the two sides meet on: neither `traffic.rs`'s nor `credits.rs`'s.
const MEET: u16 = 47_215;
/// How long any one step may take before the test gives up.
const PATIENCE: Duration = Duration::from_secs(20);
/// Where the window's range starts in left's region, and how long it is.
const RANGE_AT: usize = 256;
const RANGE: usize = 256;
/// What a provider without windows answers.
const EOPNOTSUPP: i32 = 95;

/// What one side tells the other before the pairs are connected.
fn hello(qp_num: u32, psn: u32, gid: [u8; 16]) -> [u8; 24] {
    let mut bytes = [0; 24];
    bytes[0..4].copy_from_slice(&qp_num.to_be_bytes());
    bytes[4..8].copy_from_slice(&psn.to_be_bytes());
    bytes[8..24].copy_from_slice(&gid);
    bytes
}

/// The peer's queue pair, PSN and GID from its hello.
fn heard(bytes: [u8; 24]) -> (u32, u32, [u8; 16]) {
    let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
    (word(0), word(4), bytes[8..24].try_into().expect("16 bytes"))
}

/// The bytes of write `n`.
fn pattern(n: u8) -> Vec<u8> {
    (0..RANGE)
        .map(|i| i.to_le_bytes()[0] ^ n.wrapping_mul(0x5b))
        .collect()
}

/// What a request of this test holds: the part of a bind, or nothing but its mark.
#[derive(Default)]
struct Part {
    info: abi::ibv_mw_bind_info,
    pd: *mut abi::ibv_pd,
    posted: bool,
}

// SAFETY: the test keeps the region registered until both sides are done.
unsafe impl Booked for Part {
    fn mark_posted(&mut self) {
        self.posted = true;
    }
    fn unpost(&mut self) {
        self.posted = false;
    }
}

// SAFETY: as above; the range is inside the region.
unsafe impl Windowed for Part {
    fn bind_info(&self) -> abi::ibv_mw_bind_info {
        self.info
    }
    fn pd(&self) -> *mut abi::ibv_pd {
        self.pd
    }
}

/// One side's queue pair, its completions and its data path.
struct End<'a, W: World> {
    ops: devlib_ibverbs::Bound<W, Ops>,
    done: &'a Completions<W, Part, 4>,
    qp: &'a Qp<W>,
}

impl<W: World> End<'_, W> {
    /// Waits for the next completion: the part back, and its record.
    fn wait(&self, what: &str) -> (Part, Completion) {
        let start = Instant::now();
        loop {
            // SAFETY: the table is this device's.
            unsafe { self.done.poll(&self.ops) }.expect("poll_cq");
            if let Some(ended) = self.done.next() {
                return ended;
            }
            assert!(start.elapsed() < PATIENCE, "no completion of {what}");
        }
    }

    /// Posts `wr` and waits for its completion: answers its status and opcode.
    fn run(&self, mut wr: abi::ibv_send_wr) -> (abi::ibv_wc_status, abi::ibv_wc_opcode) {
        // SAFETY: the table is this device's, and whatever the request names stays registered
        // until the pair is gone.
        unsafe {
            self.done
                .post_send(&self.ops, self.qp, &mut wr, Part::default())
        }
        .expect("the request is posted");
        let (_, record) = self.wait("a send");
        (record.wc.status, record.wc.opcode)
    }

    /// Binds `window` under `key` and waits: the part is back, still marked posted, and the
    /// range is the peer's.
    fn bind(&self, window: &Mw<W>, key: u32, part: Part) -> Part {
        // SAFETY: the table is this device's, and the part is only looked at.
        unsafe { self.done.post_bind(&self.ops, self.qp, window, key, part) }.expect("a bind");
        let (part, record) = self.wait("the bind");
        assert_eq!(
            (record.wc.status, record.wc.opcode),
            (abi::ibv_wc_status::SUCCESS, abi::ibv_wc_opcode::BIND_MW)
        );
        assert!(part.posted, "a bind's completion ends no booking");
        part
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one side of one exchange, read top to bottom"
)]
fn a_window_is_bound_written_through_invalidated_rebound_and_then_refused() {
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
    let owns = side == Side::Left;

    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let verbs = Windows::resolve(&w).expect("libibverbs resolves");
    let pd = Pd::open(&verbs, &device).unwrap_or_else(|e| panic!("{device}: {e}"));
    let ctx = pd.device().context().as_ptr();
    // SAFETY: the context is open, and the table is used only while it is.
    let ops = unsafe { verbs.resolve_for::<Ops>(ctx) }.expect("a provider with windows");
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
        access: access::LOCAL_WRITE | access::MW_BIND,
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
    // SAFETY: no pair names the queue yet, and every request on it goes through `done`.
    let done = unsafe { Completions::new(cq, Leases::<Part, 4, Completion>::new()) };
    let qp = Qp::new(
        &verbs,
        QpSpec {
            pd: &pd,
            send_cq: done.cq(),
            recv_cq: done.cq(),
            srq: None,
            cap: abi::ibv_qp_cap {
                max_send_wr: 4,
                max_recv_wr: 1,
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
    let psn = 0x3000 + qp.qp_num() % 0x1000;
    let (peer_qp, peer_psn, peer_gid) = heard(other.swap(hello(qp.qp_num(), psn, gid)));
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
    let end = End {
        ops,
        done: &done,
        qp: &qp,
    };

    if owns {
        // SAFETY: `ops` was read for the device `pd` is on.
        let mw = match unsafe { Mw::new(&end.ops, &pd) } {
            Ok(mw) => mw,
            // irdma (the E810) leaves type 2 windows out: key 0 tells right so.
            Err(e) if e.error().raw_os_error() == Some(EOPNOTSUPP) => {
                other.swap(0_u32.to_be_bytes());
                return absent(&format!("{device}'s provider allocates no type 2 window"));
            }
            Err(e) => panic!("a type 2 window: {e:?}"),
        };
        assert_eq!(pd.counts(), 4, "the window holds a count of its domain");
        let key = inc_rkey(mw.rkey());
        let at = mr.iova() + RANGE_AT as u64;
        let part = || Part {
            info: abi::ibv_mw_bind_info {
                mr: mr.as_ptr(),
                addr: at,
                length: RANGE as u64,
                mw_access_flags: access::REMOTE_WRITE.bits(),
            },
            pd: pd.as_non_null().as_ptr(),
            posted: false,
        };
        // Another window's key, and a part of another domain: refused before any call.
        for (key, pd) in [
            (key ^ 0x100, part().pd),
            (key, ptr::without_provenance_mut(64)),
        ] {
            let part = Part { pd, ..part() };
            // SAFETY: the table is this device's.
            let refused = unsafe { end.done.post_bind(&end.ops, &qp, &mw, key, part) };
            assert!(
                matches!(&refused, Err(SubmitError::Refused { code: 22, lent }) if !lent.posted),
                "refused before any call, and unmarked"
            );
        }
        assert_eq!(watch.of("ibverbs.post_send").entered, 0);
        let read = || {
            let mut got = vec![0; RANGE];
            let from = bytes.as_ptr().wrapping_add(RANGE_AT);
            // SAFETY: the range is inside the region; the write into it has completed.
            unsafe { ptr::copy_nonoverlapping(from, got.as_mut_ptr(), RANGE) };
            got
        };
        let ok = abi::ibv_wc_status::SUCCESS;
        // The receive the peer's invalidating send takes, posted before the key leaves.
        // SAFETY: the table is this device's.
        unsafe { end.done.recv_credit(&end.ops, &qp, Part::default()) }.expect("a receive");
        let out = end.bind(&mw, key, part());
        other.swap(key.to_be_bytes());
        other.swap(at.to_be_bytes());
        other.hear(b'1');
        assert_eq!(read(), pattern(1), "the first write, through the window");
        let (_, record) = end.wait("the peer's invalidating send");
        assert_eq!(
            (record.wc.status, record.wc.opcode, record.invalidated()),
            (ok, abi::ibv_wc_opcode::RECV, Some(key)),
            "the receive names the key"
        );
        // The same key again: the device accepts a rebind with the tag it had.
        let out = end.bind(&mw, key, out);
        other.tell(b'b');
        other.hear(b'2');
        assert_eq!(
            read(),
            pattern(2),
            "the second write, through the rebound window"
        );
        // SAFETY: the table is this device's.
        unsafe { end.done.post_invalidate(&end.ops, &qp, key, out) }.expect("an invalidate");
        let (_, record) = end.wait("the invalidate");
        assert_eq!(
            (record.wc.status, record.wc.opcode, record.invalidated()),
            (ok, abi::ibv_wc_opcode::LOCAL_INV, None)
        );
        other.tell(b'i');
        other.hear(b'3');
        assert_eq!(read(), pattern(2), "the stale key wrote nothing");
        mw.dealloc().expect("nothing else holds the window");
    } else {
        let key = u32::from_be_bytes(other.swap([0; 4]));
        if key == 0 {
            return absent("the peer's provider allocates no type 2 window");
        }
        let at = u64::from_be_bytes(other.swap([0; 8]));
        let write = |n: u8| {
            let from = pattern(n);
            // SAFETY: the range is inside this side's region, which no request names now.
            unsafe { ptr::copy_nonoverlapping(from.as_ptr(), bytes.as_ptr(), RANGE) };
            let mut sge = abi::ibv_sge {
                addr: mr.iova(),
                length: u32::try_from(RANGE).expect("a short range"),
                lkey: mr.lkey(),
            };
            let mut wr = abi::ibv_send_wr {
                wr_id: u64::from(n),
                sg_list: &raw mut sge,
                num_sge: 1,
                opcode: abi::ibv_wr_opcode::RDMA_WRITE,
                ..Default::default()
            };
            wr.wr.rdma = abi::ibv_send_wr_rdma {
                remote_addr: at,
                rkey: key,
            };
            end.run(wr)
        };
        let ok = abi::ibv_wc_status::SUCCESS;
        assert_eq!(write(1), (ok, abi::ibv_wc_opcode::RDMA_WRITE));
        let invalidating = abi::ibv_send_wr {
            opcode: abi::ibv_wr_opcode::SEND_WITH_INV,
            imm_data: key,
            ..Default::default()
        };
        assert_eq!(end.run(invalidating), (ok, abi::ibv_wc_opcode::SEND));
        other.tell(b'1');
        other.hear(b'b');
        assert_eq!(write(2), (ok, abi::ibv_wc_opcode::RDMA_WRITE));
        other.tell(b'2');
        other.hear(b'i');
        let (status, _) = write(3);
        assert_eq!(
            status,
            abi::ibv_wc_status::REM_ACCESS_ERR,
            "the stale key is refused"
        );
        other.tell(b'3');
    }

    drop(end);
    assert_eq!(
        done.destroy(qp).expect("the pair goes"),
        0,
        "nothing is out"
    );
    drop(done);
    mr.deregister().expect("nothing names the registration");
    drop(region);
    let count = |entry: &str| watch.of(&format!("ibverbs.{entry}"));
    if owns {
        assert_eq!(
            (count("alloc_mw").succeeded, count("dealloc_mw").succeeded),
            (1, 1)
        );
        assert_eq!(count("post_send").succeeded, 3, "two binds, an invalidate");
    } else {
        assert_eq!(count("post_send").succeeded, 4, "three writes, a send");
    }
    assert_eq!(watch.refused(), 0);
    eprintln!(
        "windows: {side:?} on {device}: bound, written through, invalidated by the peer's send, \
         rebound under the same key, written through, invalidated by the owner, and the stale key \
         refused REM_ACCESS_ERR"
    );
}
