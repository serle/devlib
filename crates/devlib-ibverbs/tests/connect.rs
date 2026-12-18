//! `Qp::connect` on the real library: two pairs on one device, each connected to the other
//! through the device's own port, reach ready to send; a pair that is not a reliable
//! connection is refused before any call; and a refused step is named, with the pair left
//! where the step before put it.
//!
//! Connecting changes nothing on a port and sends nothing. With the `test_hw` feature, a last
//! test sends one message between the two pairs, through the card, and two more show that a
//! pair's destroy hands back neither a window's bind nor a shared queue's receive. Where the library, a device or a RoCE v2
//! address is absent, each test says so and passes.

mod common;

use core::ffi::c_int;
use core::ptr;
#[cfg(feature = "test_hw")]
use std::time::Instant;

use devlib::LoadError;
use devlib::test_util::{Seen, Watch, absent};
use devlib_ibverbs::abi::{self, ibv_qp_attr_mask as mask};
use devlib_ibverbs::{_ibv_query_gid_ex, ConnectSpec, Cq, CqSpec, Pd, Qp, QpSpec, ibv_modify_qp};
use worldports::{Call, World};
use worldports_host::observed;

/// What the tests make, connect and look at.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:connect" = devlib::Version::node("IBVERBS_1.1")))]
struct Connect {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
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
    ibv_create_srq: _,
    ibv_destroy_srq: _,
    _ibv_query_gid_ex: Option<_>,
}

type Bound<W> = devlib_ibverbs::Bound<W, &'static Connect>;

/// The library, bound in `w`; `None`, said once, where it is not installed.
fn verbs<W: World>(w: &W) -> Option<Bound<W>> {
    let answer = loop {
        match Connect::resolve(w) {
            // Another test's thread is binding the library in the same world: asked again.
            Err(LoadError::NotYet { .. }) => std::thread::yield_now(),
            answer => break answer,
        }
    };
    match answer {
        Ok(verbs) => Some(verbs),
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            absent("libibverbs.so.1 is not installed");
            None
        }
        Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
    }
}

/// The first RoCE v2 address of port 1: its index and its 16 bytes.
fn roce_v2<W: World>(verbs: &Bound<W>, ctx: *mut abi::ibv_context) -> Option<(u8, [u8; 16])> {
    let newer = verbs.offered::<_ibv_query_gid_ex>()?;
    (0..16).find_map(|index| {
        let mut entry = abi::ibv_gid_entry::default();
        let size = size_of::<abi::ibv_gid_entry>();
        // SAFETY: the context is open and `entry` is valid for a write of its size.
        let asked = unsafe { newer._ibv_query_gid_ex(ctx, 1, index, &raw mut entry, 0, size) };
        // SAFETY: every bit pattern is 16 bytes.
        let raw = unsafe { entry.gid.raw };
        let v2 = asked == 0 && entry.gid_type == abi::ibv_gid_type::ROCE_V2.0 && raw != [0; 16];
        v2.then(|| (u8::try_from(index).expect("below 16"), raw))
    })
}

/// The state a pair is in, and the peer it names.
fn state<W: World>(verbs: &Bound<W>, qp: &Qp<W>) -> (abi::ibv_qp_state, u32) {
    let mut now = abi::ibv_qp_attr::default();
    let mut with = abi::ibv_qp_init_attr::default();
    let which = (mask::STATE | mask::DEST_QPN).bits().cast_signed();
    // SAFETY: the pair is live and both structures are valid for the write.
    let asked = unsafe { verbs.ibv_query_qp(qp.as_ptr(), &raw mut now, which, &raw mut with) };
    assert_eq!(asked, 0, "ibv_query_qp");
    (now.qp_state, now.dest_qp_num)
}

/// Whether a connect step was refused because the host has no route to the GID (a port whose
/// address is on no configured network): the device's to skip, not a failure of the pair.
fn unroutable(e: &std::io::Error) -> bool {
    e.raw_os_error() == Some(libc::ENETUNREACH)
}

/// Says a device was passed over for want of a route. Not a skip of the test: the other devices
/// still run, and no library or device is missing, so `DEVLIB_NO_SKIP` does not refuse it.
#[expect(clippy::print_stderr, reason = "a test says what it passed over")]
fn unrouted(name: &str) {
    eprintln!("passed over: {name}: the host has no route to the port's own GID");
}

/// One device, open, with a domain and a completion queue, on which each test makes its pairs.
fn on_each_device<W: World>(
    verbs: &Bound<W>,
    mut test: impl FnMut(&str, &Pd<W>, &Cq<W>, (u8, [u8; 16])),
) {
    let devices = common::devices(verbs);
    if devices.is_empty() {
        return absent("no RDMA device is listed");
    }
    for name in &devices {
        let pd = Pd::open(verbs, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        let Some(gid) = roce_v2(verbs, pd.device().context().as_ptr()) else {
            absent(&format!("{name}: port 1 has no RoCE v2 address"));
            continue;
        };
        let spec = CqSpec {
            device: pd.device(),
            cqe: 16,
            channel: None,
            comp_vector: 0,
            cq_context: ptr::null_mut(),
        };
        let cq = Cq::new(verbs, spec).expect("a completion queue");
        test(name, &pd, &cq, gid);
    }
}

fn pair<W: World>(verbs: &Bound<W>, pd: &Pd<W>, cq: &Cq<W>, qp_type: abi::ibv_qp_type) -> Qp<W> {
    let spec = QpSpec {
        pd,
        send_cq: cq,
        recv_cq: cq,
        srq: None,
        cap: abi::ibv_qp_cap {
            max_send_wr: 4,
            max_recv_wr: 4,
            max_send_sge: 1,
            max_recv_sge: 1,
            max_inline_data: 0,
        },
        qp_type,
        sq_sig_all: false,
        qp_context: ptr::null_mut(),
    };
    Qp::new(verbs, spec).expect("a queue pair")
}

/// What connects `from` to `to`, both on the one port.
fn toward<W: World>(from: &Qp<W>, to: &Qp<W>, (gid_index, gid): (u8, [u8; 16])) -> ConnectSpec {
    ConnectSpec {
        gid_index,
        peer_qp_num: to.qp_num(),
        peer_psn: 0x100 + to.qp_num() % 0x100,
        peer_gid: gid,
        psn: 0x100 + from.qp_num() % 0x100,
        ..ConnectSpec::default()
    }
}

#[test]
fn two_pairs_of_one_device_connect_to_each_other_and_reach_ready_to_send() {
    let Some(verbs) = verbs(&worldports_host::Host) else {
        return;
    };
    on_each_device(&verbs, |name, pd, cq, gid| {
        let (a, b) = (
            pair(&verbs, pd, cq, abi::ibv_qp_type::RC),
            pair(&verbs, pd, cq, abi::ibv_qp_type::RC),
        );
        match a.connect(&verbs, &toward(&a, &b, gid)) {
            Err(e) if unroutable(e.error()) => {
                return unrouted(name);
            }
            other => other.unwrap_or_else(|e| panic!("{name}: {e}: {:?}", e.error())),
        }
        b.connect(&verbs, &toward(&b, &a, gid))
            .unwrap_or_else(|e| panic!("{name}: {e}: {:?}", e.error()));
        assert_eq!(
            state(&verbs, &a),
            (abi::ibv_qp_state::RTS, b.qp_num()),
            "{name}"
        );
        assert_eq!(
            state(&verbs, &b),
            (abi::ibv_qp_state::RTS, a.qp_num()),
            "{name}"
        );
        println!(
            "connect: {name}: pairs {} and {} ready to send, gid {}",
            a.qp_num(),
            b.qp_num(),
            gid.0
        );
    });
}

#[test]
fn a_pair_that_is_no_reliable_connection_is_refused_before_any_call() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(verbs) = verbs(&w) else {
        return;
    };
    on_each_device(&verbs, |name, pd, cq, gid| {
        let ud = pair(&verbs, pd, cq, abi::ibv_qp_type::UD);
        assert_eq!(ud.qp_type(), abi::ibv_qp_type::UD);
        watch.reset();
        let refused = ud
            .connect(&verbs, &toward(&ud, &ud, gid))
            .expect_err("UD is refused");
        assert_eq!(refused.step(), abi::ibv_qp_state::INIT, "{name}");
        assert_eq!(refused.error().raw_os_error(), Some(libc::EINVAL), "{name}");
        assert_eq!(
            watch.of(ibv_modify_qp::ENTRY),
            Seen::default(),
            "{name}: no call"
        );
        assert_eq!(state(&verbs, &ud).0, abi::ibv_qp_state::RESET, "{name}");
    });
}

#[test]
fn a_refused_step_is_named_and_the_pair_stays_where_the_step_before_left_it() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(verbs) = verbs(&w) else {
        return;
    };
    on_each_device(&verbs, |name, pd, cq, gid| {
        let (a, b) = (
            pair(&verbs, pd, cq, abi::ibv_qp_type::RC),
            pair(&verbs, pd, cq, abi::ibv_qp_type::RC),
        );
        // Refused by the observer at the first step: the pair is still in reset.
        watch.refuse_next(ibv_modify_qp::ENTRY, "ENOMEM");
        let refused = a
            .connect(&verbs, &toward(&a, &b, gid))
            .expect_err("refused");
        assert_eq!(refused.step(), abi::ibv_qp_state::INIT, "{name}");
        assert_eq!(refused.error().raw_os_error(), Some(libc::ENOMEM), "{name}");
        assert_eq!(state(&verbs, &a).0, abi::ibv_qp_state::RESET, "{name}");
        // Refused by the library at the second: no address has this index, and the pair
        // stays in the state the first step put it in.
        let nowhere = ConnectSpec {
            gid_index: 255,
            ..toward(&b, &a, gid)
        };
        let refused = b.connect(&verbs, &nowhere).expect_err("no such address");
        assert_eq!(
            refused.step(),
            abi::ibv_qp_state::RTR,
            "{name}: {refused:?}"
        );
        assert_eq!(state(&verbs, &b).0, abi::ibv_qp_state::INIT, "{name}");
        let told: c_int = refused.error().raw_os_error().unwrap_or(0);
        assert_ne!(told, 0, "{name}");
    });
}

/// The data path, read from the open device.
#[cfg(feature = "test_hw")]
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
struct Ops {
    post_send: _,
    post_recv: _,
    poll_cq: _,
    post_srq_recv: _,
    alloc_mw: _,
    dealloc_mw: _,
}

#[cfg(feature = "test_hw")]
#[test]
fn a_message_crosses_between_two_connected_pairs_of_one_device() {
    let Some(verbs) = verbs(&worldports_host::Host) else {
        return;
    };
    on_each_device(&verbs, |name, pd, cq, gid| {
        // SAFETY: the context is open for the closure, and the table is used only inside it.
        let ops = unsafe { verbs.resolve_for::<Ops>(cq.context().as_ptr()) }.expect("every slot");
        let (a, b) = (
            pair(&verbs, pd, cq, abi::ibv_qp_type::RC),
            pair(&verbs, pd, cq, abi::ibv_qp_type::RC),
        );
        let memory = (0..512_u64).collect::<Box<[u64]>>();
        let spec = devlib_ibverbs::MrSpec {
            pd,
            range: devlib_ibverbs::Range::Host {
                addr: ptr::NonNull::from(&*memory).cast(),
                len: 4096,
            },
            access: abi::ibv_access_flags::LOCAL_WRITE,
            iova: None,
        };
        // SAFETY: `memory` outlives the region, dropped first.
        let mr: devlib_ibverbs::Mr<_> =
            unsafe { devlib_ibverbs::Mr::register(&verbs, spec) }.expect("a page registers");
        match a.connect(&verbs, &toward(&a, &b, gid)) {
            Err(e) if unroutable(e.error()) => {
                return unrouted(name);
            }
            other => other.expect("a connects"),
        }
        b.connect(&verbs, &toward(&b, &a, gid)).expect("b connects");
        let base = memory.as_ptr().addr() as u64;
        // The first 64 bytes go from a to the second 64 bytes, through b.
        let mut into = abi::ibv_sge {
            addr: base + 64,
            length: 64,
            lkey: mr.lkey(),
        };
        let mut recv = abi::ibv_recv_wr {
            wr_id: 2,
            next: ptr::null_mut(),
            sg_list: &raw mut into,
            num_sge: 1,
        };
        let mut bad = ptr::null_mut();
        // SAFETY: the pair is live and of the table's device; the region stays registered.
        let posted = unsafe { ops.post_recv(b.as_ptr(), &raw mut recv, &raw mut bad) };
        assert_eq!(posted, 0, "{name}: post_recv");
        let mut from = abi::ibv_sge {
            addr: base,
            length: 64,
            lkey: mr.lkey(),
        };
        let mut send = abi::ibv_send_wr {
            wr_id: 1,
            sg_list: &raw mut from,
            num_sge: 1,
            opcode: abi::ibv_wr_opcode::SEND,
            send_flags: abi::ibv_send_flags::SIGNALED.bits(),
            ..Default::default()
        };
        let mut bad = ptr::null_mut();
        // SAFETY: as above.
        let posted = unsafe { ops.post_send(a.as_ptr(), &raw mut send, &raw mut bad) };
        assert_eq!(posted, 0, "{name}: post_send");
        let mut done = Vec::new();
        let start = Instant::now();
        while done.len() < 2 {
            assert!(
                start.elapsed().as_secs() < 5,
                "{name}: completions {done:?}"
            );
            let mut wc = abi::ibv_wc::default();
            // SAFETY: the queue is live and of the table's device, with room for one.
            let polled = unsafe { ops.poll_cq(cq.as_ptr(), 1, &raw mut wc) };
            assert!(polled >= 0, "{name}: poll_cq");
            if polled == 1 {
                assert_eq!(
                    wc.status,
                    abi::ibv_wc_status::SUCCESS,
                    "{name}: {}",
                    wc.wr_id
                );
                done.push(wc.wr_id);
            }
        }
        // Both requests have completed: the card writes the words no more.
        assert_eq!(
            &memory[..16],
            [0, 1, 2, 3, 4, 5, 6, 7, 0, 1, 2, 3, 4, 5, 6, 7],
            "{name}"
        );
        drop((a, b));
        drop(mr);
        drop(memory);
        println!("connect: {name}: a message crossed between pairs of one device");
    });
}

/// A window's bind posted through [`Completions`] on a pair then destroyed through it: the
/// destroy is no word for the bind (the window stays bound, and a pair given the same number
/// would reach it), so the owner hands nothing back for it, unlike the pair's other requests.
#[cfg(feature = "test_hw")]
#[test]
fn a_pairs_destroy_hands_back_no_bind() {
    use devlib::lease::Leases;
    use devlib_ibverbs::{Completion, Completions, Mr, MrSpec, Mw, Range};

    let Some(verbs) = verbs(&worldports_host::Host) else {
        return;
    };
    on_each_device(&verbs, |name, pd, cq, gid| {
        // SAFETY: the context is open for the closure, and the table is used only inside it.
        let ops = unsafe { verbs.resolve_for::<Ops>(cq.context().as_ptr()) }.expect("every slot");
        // SAFETY: `ops` was read for the device `pd` is on.
        let mw = match unsafe { Mw::new(&ops, pd) } {
            Ok(mw) => mw,
            Err(e) if e.error().raw_os_error() == Some(libc::EOPNOTSUPP) => {
                println!("connect: {name}: its provider allocates no type 2 window");
                return;
            }
            Err(e) => panic!("{name}: a type 2 window: {e:?}"),
        };
        let spec = CqSpec {
            device: pd.device(),
            cqe: 8,
            channel: None,
            comp_vector: 0,
            cq_context: ptr::null_mut(),
        };
        let own = Cq::new(&verbs, spec).expect("a completion queue");
        // SAFETY: no pair names the queue yet, and every request on it goes through `done`.
        let done = unsafe { Completions::new(own, Leases::<u32, 4, Completion>::new()) };
        let (a, b) = (
            pair(&verbs, pd, done.cq(), abi::ibv_qp_type::RC),
            pair(&verbs, pd, cq, abi::ibv_qp_type::RC),
        );
        match a.connect(&verbs, &toward(&a, &b, gid)) {
            Err(e) if unroutable(e.error()) => return unrouted(name),
            other => other.expect("a connects"),
        }
        b.connect(&verbs, &toward(&b, &a, gid)).expect("b connects");
        let memory = vec![0_u64; 512].into_boxed_slice();
        let spec = MrSpec {
            pd,
            range: Range::Host {
                addr: ptr::NonNull::from(&*memory).cast(),
                len: 4096,
            },
            access: abi::ibv_access_flags::LOCAL_WRITE | abi::ibv_access_flags::MW_BIND,
            iova: None,
        };
        // SAFETY: `memory` outlives the region, dropped after it.
        let mr: Mr<_> = unsafe { Mr::register(&verbs, spec) }.expect("a page registers");
        let mut wr = abi::ibv_send_wr {
            opcode: abi::ibv_wr_opcode::BIND_MW,
            ..Default::default()
        };
        wr.bind_mw = abi::ibv_send_wr_bind_mw {
            mw: mw.as_ptr(),
            rkey: devlib_ibverbs::inc_rkey(mw.rkey()),
            bind_info: abi::ibv_mw_bind_info {
                mr: mr.as_ptr(),
                addr: mr.iova(),
                length: 256,
                mw_access_flags: abi::ibv_access_flags::REMOTE_WRITE.bits(),
            },
        };
        // SAFETY: `ops` was read for this device; the window and the region outlive the pair.
        unsafe { done.post_send(&ops, &a, &mut wr, 1) }.expect("the bind is posted");
        assert_eq!(
            done.destroy(a).expect("destroyed"),
            0,
            "{name}: no bind handed back"
        );
        // SAFETY: as above.
        unsafe { done.poll(&ops) }.expect("poll_cq");
        let record = done.next();
        if let Some((_, c)) = &record {
            assert_eq!(
                c.ended,
                devlib::lease::Ended::Device,
                "{name}: only the device's word"
            );
        }
        println!(
            "connect: {name}: the destroy handed back no bind; its record {}",
            if record.is_some() {
                "was read before the destroy cleaned it"
            } else {
                "was cleaned from the queue by the destroy, and the lease stays out"
            }
        );
        drop(b);
        let ledger = done.close().expect("no pair holds the queue");
        assert_eq!(ledger.out, 0, "{name}");
        drop(mr);
        drop(mw);
        drop(memory);
    });
}

/// Receives on a shared queue posted through [`Completions`]: one comes back at the record
/// of the pair that consumed it, and a pair's destroy hands back none of those still on the
/// shared queue, which stay for the next pair attached to it.
#[cfg(feature = "test_hw")]
#[test]
fn a_shared_queues_receives_are_no_pairs() {
    use devlib::lease::{Ended, Leases};
    use devlib_ibverbs::{Completion, Completions, Mr, MrSpec, Range, Srq, SrqSpec};

    let Some(verbs) = verbs(&worldports_host::Host) else {
        return;
    };
    on_each_device(&verbs, |name, pd, cq, gid| {
        // SAFETY: the context is open for the closure, and the table is used only inside it.
        let ops = unsafe { verbs.resolve_for::<Ops>(cq.context().as_ptr()) }.expect("every slot");
        let spec = CqSpec {
            device: pd.device(),
            cqe: 8,
            channel: None,
            comp_vector: 0,
            cq_context: ptr::null_mut(),
        };
        let own = Cq::new(&verbs, spec).expect("a completion queue");
        // SAFETY: no pair names the queue yet, and every request on it goes through `done`.
        let done = unsafe { Completions::new(own, Leases::<Mr<_>, 4, Completion>::new()) };
        let made = Srq::new(
            &verbs,
            SrqSpec {
                pd,
                attr: abi::ibv_srq_attr {
                    max_wr: 4,
                    max_sge: 1,
                    srq_limit: 0,
                },
                srq_context: ptr::null_mut(),
            },
        );
        let srq = match made {
            Ok(srq) => srq,
            Err(e) if e.error().raw_os_error() == Some(libc::EOPNOTSUPP) => {
                println!("connect: {name}: its provider makes no shared receive queue");
                return;
            }
            Err(e) => panic!("{name}: a shared receive queue: {e:?}"),
        };
        let a = pair(&verbs, pd, cq, abi::ibv_qp_type::RC);
        let b = Qp::new(
            &verbs,
            QpSpec {
                pd,
                send_cq: done.cq(),
                recv_cq: done.cq(),
                srq: Some(&srq),
                cap: abi::ibv_qp_cap {
                    max_send_wr: 1,
                    max_recv_wr: 0,
                    max_send_sge: 1,
                    max_recv_sge: 0,
                    max_inline_data: 0,
                },
                qp_type: abi::ibv_qp_type::RC,
                sq_sig_all: false,
                qp_context: ptr::null_mut(),
            },
        )
        .expect("a pair on the shared queue");
        match a.connect(&verbs, &toward(&a, &b, gid)) {
            Err(e) if unroutable(e.error()) => return unrouted(name),
            other => other.expect("a connects"),
        }
        b.connect(&verbs, &toward(&b, &a, gid)).expect("b connects");
        let memory = (0..1024_u64).collect::<Box<[u64]>>();
        let base = memory.as_ptr();
        let region = |at: usize| {
            let spec = MrSpec {
                pd,
                range: Range::Host {
                    addr: ptr::NonNull::from(&memory[at..at + 8]).cast(),
                    len: 64,
                },
                access: abi::ibv_access_flags::LOCAL_WRITE,
                iova: None,
            };
            // SAFETY: `memory` outlives every region, dropped last.
            let mr: Mr<_> = unsafe { Mr::register(&verbs, spec) }.expect("registered");
            mr
        };
        for at in [512, 520] {
            // SAFETY: `ops` was read for this device; every pair attached to `srq` (b alone)
            // sends its receive completions to `done`'s queue.
            unsafe { done.recv_shared(&ops, &srq, region(at)) }.expect("posted");
        }
        let send = region(0);
        let mut from = abi::ibv_sge {
            addr: base.addr() as u64,
            length: 64,
            lkey: send.lkey(),
        };
        let mut wr = abi::ibv_send_wr {
            wr_id: 9,
            sg_list: &raw mut from,
            num_sge: 1,
            opcode: abi::ibv_wr_opcode::SEND,
            send_flags: abi::ibv_send_flags::SIGNALED.bits(),
            ..Default::default()
        };
        let mut bad = ptr::null_mut();
        // SAFETY: the pair is live and of the table's device; the region stays registered.
        let posted = unsafe { ops.post_send(a.as_ptr(), &raw mut wr, &raw mut bad) };
        assert_eq!(posted, 0, "{name}: post_send");
        let start = Instant::now();
        let (landed, record) = loop {
            // SAFETY: as above.
            unsafe { done.poll(&ops) }.expect("poll_cq");
            if let Some(got) = done.next() {
                break got;
            }
            assert!(
                start.elapsed().as_secs() < 5,
                "{name}: no receive completed"
            );
        };
        assert_eq!(record.ended, Ended::Device, "{name}");
        assert_eq!(record.wc.status, abi::ibv_wc_status::SUCCESS, "{name}");
        assert_eq!(
            record.wc.qp_num,
            b.qp_num(),
            "{name}: the consuming pair's record"
        );
        assert_eq!(record.wc.byte_len, 64, "{name}");
        drop(landed);
        let (number, out) = (b.qp_num(), done.outstanding());
        assert_eq!(
            done.destroy(b).expect("destroyed"),
            0,
            "{name}: none handed back"
        );
        assert_eq!(
            done.outstanding(),
            out,
            "{name}: the other receive stays out"
        );
        // The shared queue's destroy ends what it holds: the device reaches it no more.
        drop(srq);
        let ledger = done.close().expect("no pair holds the queue");
        assert_eq!(ledger.out, 0, "{name}");
        drop((a, send));
        assert_eq!(
            &memory[512..520],
            &memory[..8],
            "{name}: the message landed"
        );
        drop(memory);
        println!(
            "connect: {name}: a shared queue's receive came back with pair {number}'s record; \
             its destroy handed back none of the {out} left"
        );
    });
}
