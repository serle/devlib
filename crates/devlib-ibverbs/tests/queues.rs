//! Completion channels and queues, queue pairs, shared receive queues, address handles, the
//! port queries and the data path's slots on the real library, on every device the host
//! lists, in a world whose observer is told every call: each is counted, each one that can be
//! refused is refused in turn, and after every run what was created was destroyed.
//!
//! It opens each device, pins one page, and creates, moves, queries and destroys objects on
//! it. It sends nothing and changes no setting of a device or a port: the one queue pair
//! goes from reset to init to error, which flushes the one receive request it was given.
//! Where the library or a device is absent, each test says so and passes.

mod common;

use core::ffi::{c_int, c_void};
use core::num::NonZeroI32;
use core::ptr::{self, NonNull};
use std::collections::BTreeMap;
use std::os::fd::{AsFd, AsRawFd};

use common::{Undo, errno, readable, set_nonblocking, untouched};
use devlib::LoadError;
use devlib::test_util::{Seen, Watch, absent};
use devlib_ibverbs::abi::{self, ibv_qp_attr_mask as mask};
use devlib_ibverbs::{
    _ibv_query_gid_ex, CompChannel, Cq, CqSpec, Device, Ibverbs, Pd, Qp, QpSpec, ibv_alloc_pd,
    ibv_create_ah, ibv_create_comp_channel, ibv_create_cq, ibv_create_qp, ibv_create_srq,
    ibv_get_async_event, ibv_get_cq_event, ibv_get_pkey_index, ibv_modify_qp, ibv_modify_srq,
    ibv_query_pkey, ibv_query_port, ibv_query_qp, ibv_query_srq, ibv_reg_mr, ibv_resize_cq,
    poll_cq, port_attr, post_recv, post_srq_recv, query_port, req_notify_cq,
};
use worldports::{Call, LibraryCall, World};
use worldports_host::observed;

/// Every entry the walk calls that is found by name.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:queues" = devlib::Version::node("IBVERBS_1.5")))]
struct Walk {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
    ibv_alloc_pd: _,
    ibv_dealloc_pd: _,
    ibv_reg_mr: _,
    ibv_dereg_mr: _,
    ibv_query_pkey: _,
    ibv_get_pkey_index: _,
    /// Newer than the table's floor: absent from an old library.
    _ibv_query_gid_ex: Option<_>,
    ibv_create_comp_channel: _,
    ibv_destroy_comp_channel: _,
    ibv_create_cq: _,
    ibv_resize_cq: _,
    ibv_destroy_cq: _,
    ibv_get_cq_event: _,
    ibv_ack_cq_events: _,
    ibv_create_srq: _,
    ibv_modify_srq: _,
    ibv_query_srq: _,
    ibv_destroy_srq: _,
    ibv_create_qp: _,
    ibv_modify_qp: _,
    ibv_query_qp: _,
    ibv_destroy_qp: _,
    ibv_create_ah: _,
    ibv_destroy_ah: _,
    ibv_get_async_event: _,
    ibv_is_fork_initialized: Option<_>,
}

/// What is read from an open device: its data path, and the port query's two ways.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
struct Ops {
    post_send: _,
    post_recv: _,
    post_srq_recv: _,
    poll_cq: _,
    req_notify_cq: _,
    /// Absent from a context of the first ABI.
    query_port: Option<_>,
    ibv_query_port: _,
}

type Bound<W> = devlib_ibverbs::Bound<W, &'static Walk>;

/// Where a walk stopped: the entry, and its answer (the code returned, the `errno` of a null
/// answer, or -1).
#[derive(Debug, PartialEq, Eq)]
struct Stopped {
    entry: &'static str,
    answer: c_int,
}

/// A returned code: 0 goes on.
fn code(entry: &'static str, answer: c_int) -> Result<(), Stopped> {
    if answer == 0 {
        Ok(())
    } else {
        Err(Stopped { entry, answer })
    }
}

/// A returned pointer: null stops with `errno`.
fn made<T>(entry: &'static str, answer: *mut T) -> Result<NonNull<T>, Stopped> {
    NonNull::new(answer).ok_or_else(|| Stopped {
        entry,
        answer: errno(),
    })
}

/// What a completed walk learned of the device.
#[derive(Debug, Default)]
struct Walked {
    /// The port's state and link layer.
    port: (u32, u8),
    /// Whether the context has its own `query_port`.
    own_query: bool,
    /// The first partition key, as the wire has it.
    pkey: u16,
    /// How many entries the queue was granted for the 16 asked for.
    cqe: u32,
    /// What resizing the queue answered.
    resized: c_int,
    /// Whether the device has shared receive queues, and what setting a limit answered.
    srq: Option<c_int>,
    /// Whether asking for an event on an empty queue raised one at once.
    early: bool,
    /// The queue pair's number.
    qp_num: u32,
    /// Whether the flushed receive raised an event on the channel, and came out of the queue.
    flushed: (bool, bool),
    /// Whether the host could resolve a path to the port's own address.
    ah: bool,
    /// What `ibv_is_fork_initialized` answered.
    fork: Option<abi::ibv_fork_status>,
}

/// The walk on the device called `name`. Whatever stops it, everything made up to there is
/// unmade first.
#[expect(clippy::too_many_lines, reason = "one walk, read top to bottom")]
fn walk<W: World>(verbs: &Bound<W>, name: &str) -> Result<Walked, Stopped> {
    let mut walked = Walked::default();
    let stopped_at = |e: devlib_ibverbs::CreateError<_>| Stopped {
        entry: devlib_ibverbs::ibv_open_device::ENTRY,
        answer: e.error().raw_os_error().unwrap_or(0),
    };
    // Dropped last: every owner below holds a count of it.
    let device = Device::open(verbs, name).map_err(stopped_at)?;
    let context = device.context();
    let ctx = context.as_ptr();
    // SAFETY: the context is open, and the table is used only while it is.
    let ops = unsafe { verbs.resolve_for::<Ops>(ctx) }.expect("a provider has every slot");

    // The port, asked the header's way, the context's own way, and the exported way.
    let mut attr = abi::ibv_port_attr {
        gid_tbl_len: -7,
        ..Default::default()
    };
    // SAFETY: the context is open and `attr` is valid for the write; ports count from 1.
    code(port_attr::ENTRY, unsafe {
        ops.port_attr(ctx, 1, &raw mut attr)
    })?;
    assert!(
        attr.gid_tbl_len > 0 && (1..=5).contains(&attr.state.0),
        "{name}: state {:?}",
        attr.state
    );
    walked.port = (attr.state.0, attr.link_layer);
    if let Some(own) = ops.offered::<query_port>() {
        let mut whole = abi::ibv_port_attr::default();
        let len = size_of::<abi::ibv_port_attr>();
        // SAFETY: as above, for a write of the whole structure.
        code(query_port::ENTRY, unsafe {
            own.query_port(ctx, 1, &raw mut whole, len)
        })?;
        assert_eq!(
            (whole.state, whole.gid_tbl_len),
            (attr.state, attr.gid_tbl_len)
        );
        walked.own_query = true;
    }
    let mut old = abi::ibv_port_attr {
        active_speed_ex: 0x7777_7777,
        ..Default::default()
    };
    // SAFETY: as above; the exported function writes the structure's leading part.
    code(ibv_query_port::ENTRY, unsafe {
        ops.ibv_query_port(ctx, 1, (&raw mut old).cast())
    })?;
    assert_eq!((old.state, old.gid_tbl_len), (attr.state, attr.gid_tbl_len));
    assert_eq!(
        old.active_speed_ex, 0x7777_7777,
        "the exported function stops at `flags`"
    );

    let mut pkey: abi::__be16 = 0x7777;
    // SAFETY: the context is open and `pkey` is valid for the write.
    code(ibv_query_pkey::ENTRY, unsafe {
        verbs.ibv_query_pkey(ctx, 1, 0, &raw mut pkey)
    })?;
    assert_ne!(pkey, 0x7777, "{name}");
    walked.pkey = pkey;
    // SAFETY: the context is open.
    let index = unsafe { verbs.ibv_get_pkey_index(ctx, 1, pkey) };
    code(ibv_get_pkey_index::ENTRY, index.min(0))?;
    assert_eq!(index, 0, "{name}: the key just read from index 0");

    let mut entry = abi::ibv_gid_entry {
        port_num: 77,
        ..Default::default()
    };
    if let Some(newer) = verbs.offered::<_ibv_query_gid_ex>() {
        let size = size_of::<abi::ibv_gid_entry>();
        // SAFETY: the context is open and `entry` is valid for a write of its size.
        let answer = unsafe { newer._ibv_query_gid_ex(ctx, 1, 0, &raw mut entry, 0, size) };
        code(_ibv_query_gid_ex::ENTRY, answer)?;
        assert_eq!((entry.port_num, entry.gid_index), (1, 0), "{name}");
    }

    let pd = Pd::new(verbs, &device).map_err(|e| Stopped {
        entry: ibv_alloc_pd::ENTRY,
        answer: e.error().raw_os_error().unwrap_or(0),
    })?;
    let mut page = vec![0_u64; 512].into_boxed_slice();
    let access = abi::ibv_access_flags::LOCAL_WRITE.bits().cast_signed();
    // SAFETY: the domain is live, and `page` outlives the region, which the guard deregisters.
    let mr = unsafe {
        verbs.ibv_reg_mr(
            pd.as_non_null().as_ptr(),
            page.as_mut_ptr().cast(),
            4096,
            access,
        )
    };
    let mr = made(ibv_reg_mr::ENTRY, mr)?;
    let _dereg = Undo(|| {
        // SAFETY: the region is live, no request names it any more, and it is not used again.
        let gone = unsafe { verbs.always().ibv_dereg_mr(mr.as_ptr()) };
        assert_eq!(gone, 0, "ibv_dereg_mr");
    });
    // SAFETY: the library answered a live region.
    let lkey = unsafe { mr.read() }.lkey;
    let mut sge = abi::ibv_sge {
        addr: page.as_ptr().addr() as u64,
        length: 64,
        lkey,
    };

    // Where a creation stopped the walk: the error's type says which, so the entry is given.
    fn stopped<S>(entry: &'static str) -> impl Fn(devlib_ibverbs::CreateError<S>) -> Stopped {
        move |e| Stopped {
            entry,
            answer: e.error().raw_os_error().unwrap_or(0),
        }
    }
    let channel =
        CompChannel::new(verbs, &device).map_err(stopped(ibv_create_comp_channel::ENTRY))?;
    let word = ptr::without_provenance_mut::<c_void>(0xC0);
    let spec = CqSpec {
        device: &device,
        cqe: 16,
        channel: Some(&channel),
        comp_vector: 0,
        cq_context: word,
    };
    let cq = Cq::new(verbs, spec).map_err(stopped(ibv_create_cq::ENTRY))?;
    assert!(cq.cqe() >= 16, "{name}: {cq:?}");
    walked.cqe = cq.cqe();
    // SAFETY: the queue is live and nothing polls it meanwhile.
    walked.resized = unsafe { verbs.ibv_resize_cq(cq.as_ptr(), 64) };
    if ![0, libc::EOPNOTSUPP, libc::ENOSYS].contains(&walked.resized) {
        return Err(Stopped {
            entry: ibv_resize_cq::ENTRY,
            answer: walked.resized,
        });
    }

    // One event at the next completion; none yet, and an empty queue.
    // SAFETY: the queue is live and of the context the table was read for.
    code(req_notify_cq::ENTRY, unsafe {
        ops.req_notify_cq(cq.as_ptr(), 0)
    })?;
    let mut wcs = [abi::ibv_wc::default(); 4];
    // SAFETY: as above, and `wcs` has room for four completions.
    let polled = unsafe { ops.poll_cq(cq.as_ptr(), 4, wcs.as_mut_ptr()) };
    code(poll_cq::ENTRY, polled.min(0))?;
    assert_eq!(polled, 0, "{name}: nothing was posted");
    set_nonblocking(channel.as_fd().as_raw_fd());
    // Takes the channel's next event, where one waits, and acknowledges it at once: a queue
    // with an event outstanding cannot be destroyed.
    let event = || {
        let (mut of, mut its) = (untouched::<abi::ibv_cq>(), untouched::<c_void>());
        // SAFETY: the channel is live and both out arguments are valid for a write.
        let got = unsafe { verbs.ibv_get_cq_event(channel.as_ptr(), &raw mut of, &raw mut its) };
        if got != 0 {
            assert_eq!(got, -1, "{name}: ibv_get_cq_event");
            return false;
        }
        // SAFETY: the event names a live queue, which was answered this one event.
        unsafe { verbs.ibv_ack_cq_events(of, 1) };
        assert_eq!(
            (of, its),
            (cq.as_ptr(), word),
            "{name}: the event names the queue"
        );
        true
    };
    // A provider may raise the event asked for at once, on an empty queue: it is then asked
    // for again, so that the flush below has one to raise.
    walked.early = event();
    if walked.early {
        // SAFETY: the queue is live and of the context the table was read for.
        code(req_notify_cq::ENTRY, unsafe {
            ops.req_notify_cq(cq.as_ptr(), 0)
        })?;
    }
    // SAFETY: the context is open, and the library does not write the field after opening.
    set_nonblocking(unsafe { context.read() }.async_fd);
    let mut report = abi::ibv_async_event::default();
    // SAFETY: the context is open and `report` is valid for the write.
    let none = unsafe { verbs.ibv_get_async_event(ctx, &raw mut report) };
    assert_eq!(none, -1, "{name}: no event waits");

    // A shared receive queue, where the device has them: asked, limited, and given a request.
    let mut init = abi::ibv_srq_init_attr {
        srq_context: ptr::null_mut(),
        attr: abi::ibv_srq_attr {
            max_wr: 16,
            max_sge: 1,
            srq_limit: 0,
        },
    };
    // SAFETY: the domain is live and `init` is valid; the queue is destroyed by the guard.
    let srq = unsafe { verbs.ibv_create_srq(pd.as_non_null().as_ptr(), &raw mut init) };
    match made(ibv_create_srq::ENTRY, srq) {
        Err(Stopped {
            answer: libc::EOPNOTSUPP,
            ..
        }) => {}
        Err(stopped) => return Err(stopped),
        Ok(srq) => {
            let srq = srq.as_ptr();
            let _destroy = Undo(|| {
                // SAFETY: the queue is live, no queue pair names it, and it is not used again.
                let gone = unsafe { verbs.always().ibv_destroy_srq(srq) };
                assert_eq!(gone, 0, "ibv_destroy_srq");
            });
            let mut has = abi::ibv_srq_attr {
                max_wr: 0,
                max_sge: 0,
                srq_limit: 77,
            };
            // SAFETY: the queue is live and `has` is valid for the write.
            code(ibv_query_srq::ENTRY, unsafe {
                verbs.ibv_query_srq(srq, &raw mut has)
            })?;
            assert!(
                has.max_wr >= 16 && has.srq_limit == 0,
                "{name}: {} {}",
                has.max_wr,
                has.srq_limit
            );
            let mut limit = abi::ibv_srq_attr {
                srq_limit: 1,
                ..has
            };
            let which = abi::ibv_srq_attr_mask::LIMIT.bits().cast_signed();
            // SAFETY: the queue is live and `limit` is valid for the read.
            let limited = unsafe { verbs.ibv_modify_srq(srq, &raw mut limit, which) };
            if ![0, libc::EOPNOTSUPP, libc::ENOSYS, libc::EINVAL].contains(&limited) {
                return Err(Stopped {
                    entry: ibv_modify_srq::ENTRY,
                    answer: limited,
                });
            }
            walked.srq = Some(limited);
            let mut wr = abi::ibv_recv_wr {
                wr_id: 7,
                next: ptr::null_mut(),
                sg_list: &raw mut sge,
                num_sge: 1,
            };
            let mut bad = untouched::<abi::ibv_recv_wr>();
            // SAFETY: the queue is live and of the table's context; the request and its
            // memory outlive the queue, which is destroyed before the region.
            let posted = unsafe { ops.post_srq_recv(srq, &raw mut wr, &raw mut bad) };
            code(post_srq_recv::ENTRY, posted)?;
        }
    }

    // A queue pair: created, moved to init, asked, given a receive, and moved to error,
    // which flushes the receive into the completion queue.
    let spec = QpSpec {
        pd: &pd,
        send_cq: &cq,
        recv_cq: &cq,
        srq: None,
        cap: abi::ibv_qp_cap {
            max_send_wr: 16,
            max_recv_wr: 16,
            max_send_sge: 1,
            max_recv_sge: 1,
            max_inline_data: 0,
        },
        qp_type: abi::ibv_qp_type::RC,
        sq_sig_all: false,
        qp_context: ptr::null_mut(),
    };
    let qp = Qp::new(verbs, spec).map_err(stopped(ibv_create_qp::ENTRY))?;
    assert!(
        qp.qp_num() != 0 && qp.cap().max_recv_wr >= 16,
        "{name}: {qp:?}"
    );
    walked.qp_num = qp.qp_num();
    let mut to = abi::ibv_qp_attr {
        qp_state: abi::ibv_qp_state::INIT,
        port_num: 1,
        ..Default::default()
    };
    let which = (mask::STATE | mask::PKEY_INDEX | mask::PORT | mask::ACCESS_FLAGS).bits();
    // SAFETY: the pair is live and `to` is valid for the read.
    let moved = unsafe { verbs.ibv_modify_qp(qp.as_ptr(), &raw mut to, which.cast_signed()) };
    code(ibv_modify_qp::ENTRY, moved)?;
    let mut now = abi::ibv_qp_attr {
        qp_state: abi::ibv_qp_state::UNKNOWN,
        ..Default::default()
    };
    let mut with = abi::ibv_qp_init_attr::default();
    let which = mask::STATE.bits().cast_signed();
    // SAFETY: the pair is live and both structures are valid for the write.
    let asked = unsafe { verbs.ibv_query_qp(qp.as_ptr(), &raw mut now, which, &raw mut with) };
    code(ibv_query_qp::ENTRY, asked)?;
    assert_eq!(
        (now.qp_state, with.qp_type),
        (abi::ibv_qp_state::INIT, abi::ibv_qp_type::RC)
    );
    let mut wr = abi::ibv_recv_wr {
        wr_id: 9,
        next: ptr::null_mut(),
        sg_list: &raw mut sge,
        num_sge: 1,
    };
    let mut bad = untouched::<abi::ibv_recv_wr>();
    // SAFETY: the pair is live and of the table's context; the request and its memory
    // outlive the pair, which is destroyed before the region.
    code(post_recv::ENTRY, unsafe {
        ops.post_recv(qp.as_ptr(), &raw mut wr, &raw mut bad)
    })?;
    let mut to = abi::ibv_qp_attr {
        qp_state: abi::ibv_qp_state::ERR,
        ..Default::default()
    };
    let which = mask::STATE.bits().cast_signed();
    // SAFETY: the pair is live and `to` is valid for the read.
    code(ibv_modify_qp::ENTRY, unsafe {
        verbs.ibv_modify_qp(qp.as_ptr(), &raw mut to, which)
    })?;
    walked.flushed.0 = readable(channel.as_fd().as_raw_fd(), 2000) && event();
    // SAFETY: the queue is live and of the table's context, and `wcs` has room for four.
    let polled = unsafe { ops.poll_cq(cq.as_ptr(), 4, wcs.as_mut_ptr()) };
    code(poll_cq::ENTRY, polled.min(0))?;
    if polled == 1 {
        let wc = wcs[0];
        assert_eq!(
            (wc.wr_id, wc.status),
            (9, abi::ibv_wc_status::WR_FLUSH_ERR),
            "{name}"
        );
        assert_eq!(wc.qp_num, qp.qp_num(), "{name}");
        walked.flushed.1 = true;
    }

    // An address handle to the port's own first address.
    let mut path = abi::ibv_ah_attr {
        grh: abi::ibv_global_route {
            dgid: entry.gid,
            hop_limit: 1,
            ..Default::default()
        },
        is_global: 1,
        port_num: 1,
        ..Default::default()
    };
    if verbs.offered::<_ibv_query_gid_ex>().is_some() {
        // SAFETY: the domain is live and `path` is valid for the read.
        let ah = unsafe { verbs.ibv_create_ah(pd.as_non_null().as_ptr(), &raw mut path) };
        match made(ibv_create_ah::ENTRY, ah) {
            // The host routes this port's own address through another interface.
            Err(Stopped {
                answer: libc::ENETUNREACH,
                ..
            }) => {}
            Err(stopped) => return Err(stopped),
            Ok(ah) => {
                // SAFETY: the handle is live, no request names it, and it is not used again.
                let gone = unsafe { verbs.always().ibv_destroy_ah(ah.as_ptr()) };
                assert_eq!(gone, 0, "ibv_destroy_ah");
                walked.ah = true;
            }
        }
    }
    walked.fork = verbs
        .offered::<devlib_ibverbs::ibv_is_fork_initialized>()
        .map(|verbs| {
            // SAFETY: the function takes nothing and reads the library's own state.
            unsafe { verbs.ibv_is_fork_initialized() }
        });
    drop(qp);
    Ok(walked)
}

/// The table in `w` and the devices it lists; `None`, said once, where this machine has no
/// libibverbs or no device.
fn verbs<W: World>(w: &W) -> Option<(Bound<W>, Vec<String>)> {
    let verbs = match Walk::resolve(w) {
        Ok(verbs) => verbs,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            absent("libibverbs.so.1 is not installed");
            return None;
        }
        Err(LoadError::DriverTooOld { .. }) => {
            absent("the library is older than IBVERBS_1.5");
            return None;
        }
        Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
    };
    let devices = common::devices(&verbs);
    if devices.is_empty() {
        absent("no RDMA device is listed");
        return None;
    }
    Some((verbs, devices))
}

/// Everything created was destroyed: each creating entry succeeded as often as its destroying
/// entry ran, and no destroy failed.
fn assert_nothing_leaks(watch: &Watch) {
    for (made, unmade) in [
        ("ibv_open_device", "ibv_close_device"),
        ("ibv_alloc_pd", "ibv_dealloc_pd"),
        ("ibv_reg_mr", "ibv_dereg_mr"),
        ("ibv_create_comp_channel", "ibv_destroy_comp_channel"),
        ("ibv_create_cq", "ibv_destroy_cq"),
        ("ibv_create_srq", "ibv_destroy_srq"),
        ("ibv_create_qp", "ibv_destroy_qp"),
        ("ibv_create_ah", "ibv_destroy_ah"),
    ] {
        let (made, unmade) = (format!("ibverbs.{made}"), format!("ibverbs.{unmade}"));
        assert_eq!(
            watch.of(&made).succeeded,
            watch.of(&unmade).succeeded,
            "{made} against {unmade}"
        );
        assert_eq!(watch.of(&unmade).failed, 0, "{unmade} failed");
    }
}

/// How often each entry is told in a walk that completes: every entry of the catalogue but
/// `ibv_get_device_name`, which the search for the device calls once per device passed.
fn expected(walked: &Walked) -> BTreeMap<&'static str, u32> {
    let srq = u32::from(walked.srq.is_some());
    let (early, event) = (u32::from(walked.early), u32::from(walked.flushed.0));
    let mut counts: BTreeMap<_, _> = Ibverbs::ENTRIES.iter().map(|entry| (*entry, 0)).collect();
    counts.remove("ibv_get_device_name");
    // The one call of the catalogue, which is this crate's code and no entry of the library.
    counts.insert("port_attr", 0);
    let told = [
        ("ibv_get_device_list", 1),
        ("ibv_free_device_list", 1),
        ("ibv_open_device", 1),
        ("ibv_close_device", 1),
        // The header's way, which calls the context's own, then that one directly; and the
        // exported function.
        ("port_attr", 1),
        ("query_port", 2 * u32::from(walked.own_query)),
        ("ibv_query_port", 1 + u32::from(!walked.own_query)),
        ("ibv_query_pkey", 1),
        ("ibv_get_pkey_index", 1),
        ("_ibv_query_gid_ex", 1),
        ("ibv_alloc_pd", 1),
        ("ibv_dealloc_pd", 1),
        ("ibv_reg_mr", 1),
        ("ibv_dereg_mr", 1),
        ("ibv_create_comp_channel", 1),
        ("ibv_destroy_comp_channel", 1),
        ("ibv_create_cq", 1),
        ("ibv_resize_cq", 1),
        ("ibv_destroy_cq", 1),
        ("req_notify_cq", 1 + early),
        ("poll_cq", 2),
        // Once on the empty channel, and once after the flush where it became readable.
        ("ibv_get_cq_event", 1 + event),
        ("ibv_ack_cq_events", early + event),
        ("ibv_get_async_event", 1),
        ("ibv_create_srq", 1),
        ("ibv_query_srq", srq),
        ("ibv_modify_srq", srq),
        ("post_srq_recv", srq),
        ("ibv_destroy_srq", srq),
        ("ibv_create_qp", 1),
        ("ibv_modify_qp", 2),
        ("ibv_query_qp", 1),
        ("post_recv", 1),
        ("ibv_destroy_qp", 1),
        ("ibv_create_ah", 1),
        ("ibv_destroy_ah", u32::from(walked.ah)),
        ("ibv_is_fork_initialized", 1),
    ];
    for (entry, count) in told {
        *counts
            .get_mut(entry)
            .unwrap_or_else(|| panic!("{entry} is no entry")) = count;
    }
    counts
}

#[test]
fn every_device_is_walked_call_by_call_and_left_as_it_was() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some((verbs, devices)) = verbs(&w) else {
        return;
    };
    for name in &devices {
        watch.reset();
        let walked = walk(&verbs, name).unwrap_or_else(|s| panic!("{name}: stopped at {s:?}"));
        // This machine's library is rdma-core 61: every context has its own port query, and
        // the kernel keeps registered pages whole across a fork.
        assert!(walked.own_query, "{name}: {walked:?}");
        assert_eq!(walked.fork, Some(abi::ibv_fork_status::UNNEEDED), "{name}");
        assert_eq!(walked.pkey, 0xffff, "{name}: the default partition");
        assert_eq!(walked.flushed, (true, true), "{name}: {walked:?}");
        for (entry, count) in expected(&walked) {
            let seen = watch.of(&format!("ibverbs.{entry}"));
            assert_eq!(
                seen.entered, count,
                "{name}: {entry}: {seen:?} in {walked:?}"
            );
            assert_eq!(seen.refused, 0, "{name}: {entry}");
        }
        assert!(watch.sites().is_empty());
        assert_nothing_leaks(&watch);
    }
}

/// The entries of the walk a test may refuse, each with its codes.
fn refusable() -> Vec<(&'static str, &'static [(&'static str, NonZeroI32)])> {
    macro_rules! rows {
        ($($entry:ident),* $(,)?) => {
            vec![$((
                <devlib_ibverbs::$entry as Call>::ENTRY,
                <devlib_ibverbs::$entry as LibraryCall>::CODES,
            )),*]
        };
    }
    rows![
        ibv_open_device,
        port_attr,
        query_port,
        ibv_query_port,
        ibv_query_pkey,
        ibv_get_pkey_index,
        _ibv_query_gid_ex,
        ibv_alloc_pd,
        ibv_reg_mr,
        ibv_create_comp_channel,
        ibv_create_cq,
        ibv_resize_cq,
        req_notify_cq,
        poll_cq,
        ibv_get_cq_event,
        ibv_get_async_event,
        ibv_create_srq,
        ibv_query_srq,
        ibv_modify_srq,
        post_srq_recv,
        ibv_create_qp,
        ibv_modify_qp,
        ibv_query_qp,
        post_recv,
        ibv_create_ah,
    ]
}

#[test]
fn each_refusable_call_refused_stops_the_walk_with_its_answer_and_leaks_nothing() {
    const SRQ: [&str; 3] = [
        "ibverbs.ibv_query_srq",
        "ibverbs.ibv_modify_srq",
        "ibverbs.post_srq_recv",
    ];
    let (mut refusals, mut unreached) = (0, 0);
    for (entry, codes) in refusable() {
        assert!(!codes.is_empty(), "{entry} lists a failure to ask for");
        for (code, number) in codes {
            let watch = Watch::family("ibverbs");
            let w = observed! { observer: watch.clone() };
            let Some((verbs, devices)) = verbs(&w) else {
                return;
            };
            watch.reset();
            watch.refuse_next(entry, code);
            let walked = walk(&verbs, &devices[0]);
            let seen = watch.of(entry);
            assert_nothing_leaks(&watch);
            if seen == Seen::default() && SRQ.contains(&entry) {
                // The first device has no shared receive queues: the walk never got here.
                assert!(walked.is_ok_and(|walked| walked.srq.is_none()), "{entry}");
                unreached += 1;
                continue;
            }
            refusals += 1;
            assert_eq!(seen.refused, 1, "{entry} refused with {code}: {seen:?}");
            // A reading of an event that fails says only that none waits, and a path the
            // host cannot route is a device without one: the walk goes on.
            let goes_on = [ibv_get_cq_event::ENTRY, ibv_get_async_event::ENTRY].contains(&entry)
                || (entry, *code) == (ibv_create_ah::ENTRY, "ENETUNREACH");
            if goes_on {
                assert!(walked.is_ok(), "{entry} refused with {code}: {walked:?}");
                continue;
            }
            // The header's port query answers what the context's own did.
            let at = if entry == query_port::ENTRY {
                port_attr::ENTRY
            } else {
                entry
            };
            let answer = if *code == "FAILED" { -1 } else { number.get() };
            assert_eq!(
                walked.err(),
                Some(Stopped { entry: at, answer }),
                "{entry} refused with {code}"
            );
            assert_eq!(
                seen,
                Seen::REFUSED,
                "{entry}: told once, and the function never called"
            );
        }
    }
    // Every code is refused, or is one of a shared receive queue the first device lacks.
    assert!(
        refusals + unreached >= 39,
        "25 entries of the walk, with their codes: {refusals}, and {unreached} not reached"
    );
}
