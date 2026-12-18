//! `Qp`, and the `Cq`, `CompChannel` and `Srq` under it, on the real library, in a world whose
//! observer is told every call: each owner holds a count of what it was made from, so the
//! objects are destroyed children first whatever order the program drops them in; a refused
//! creation gives the spec back; a refused destroy gives the owner back, still live; a parent
//! asked to go while a child holds it is refused with no call; and a drop destroys whatever a
//! test asked of the call before.
//!
//! It opens a device and creates and destroys objects on it; it sends nothing and changes
//! nothing on a card. Where the library or a device is absent, each test says so and passes.

mod common;

use core::ptr::{self, NonNull};
use std::os::fd::{AsFd, AsRawFd};

use common::errno;
use devlib::LoadError;
use devlib::test_util::{Seen, Watch, absent};
use devlib_ibverbs::{
    CompChannel, Cq, CqSpec, Pd, Qp, QpSpec, Srq, SrqSpec, abi, ibv_create_comp_channel,
    ibv_create_cq, ibv_create_qp, ibv_destroy_comp_channel, ibv_destroy_cq, ibv_destroy_qp,
};
use worldports::{Call, LibraryCall, World};
use worldports_host::observed;

/// What the three owners need, and what opens the device they are made on.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:queues" = devlib::Version::node("IBVERBS_1.1")))]
struct Queues {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
    ibv_alloc_pd: _,
    ibv_dealloc_pd: _,
    ibv_create_comp_channel: _,
    ibv_destroy_comp_channel: _,
    ibv_create_cq: _,
    ibv_destroy_cq: _,
    ibv_create_qp: _,
    ibv_destroy_qp: _,
    ibv_create_srq: _,
    ibv_destroy_srq: _,
}

type Bound<W> = devlib_ibverbs::Bound<W, &'static Queues>;

/// A device, open, with one protection domain.
struct Domain<W: World> {
    verbs: Bound<W>,
    pd: Pd<W>,
}

impl<W: World> Domain<W> {
    /// The `index`th device the host lists; `None`, said once, where this machine has no
    /// libibverbs or lists no such device.
    fn open(w: &W, index: usize) -> Option<Self> {
        let verbs = match Queues::resolve(w) {
            Ok(verbs) => verbs,
            Err(LoadError::NotOffered { symbol: None, .. }) => {
                absent("libibverbs.so.1 is not installed");
                return None;
            }
            Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
        };
        let devices = common::devices(&verbs);
        let Some(name) = devices.get(index) else {
            absent(&format!("the host lists {} RDMA devices", devices.len()));
            return None;
        };
        let pd = Pd::open(&verbs, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        Some(Self { verbs, pd })
    }

    fn context(&self) -> NonNull<abi::ibv_context> {
        self.pd.device().context()
    }

    fn channel(&self) -> CompChannel<W> {
        CompChannel::new(&self.verbs, self.pd.device()).expect("a completion channel")
    }

    fn cq_spec<'a>(&'a self, channel: Option<&'a CompChannel<W>>) -> CqSpec<'a, W> {
        CqSpec {
            device: self.pd.device(),
            cqe: 16,
            channel,
            comp_vector: 0,
            cq_context: ptr::null_mut(),
        }
    }

    fn cq(&self, channel: Option<&CompChannel<W>>) -> Cq<W> {
        Cq::new(&self.verbs, self.cq_spec(channel)).expect("a completion queue")
    }

    fn qp_spec<'a>(&'a self, cq: &'a Cq<W>) -> QpSpec<'a, W> {
        QpSpec {
            pd: &self.pd,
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
            qp_type: abi::ibv_qp_type::RC,
            sq_sig_all: true,
            qp_context: ptr::null_mut(),
        }
    }
}

/// The three creating entries, each with its destroying one.
const PAIRS: [(&str, &str); 3] = [
    (
        ibv_create_comp_channel::ENTRY,
        ibv_destroy_comp_channel::ENTRY,
    ),
    (ibv_create_cq::ENTRY, ibv_destroy_cq::ENTRY),
    (ibv_create_qp::ENTRY, ibv_destroy_qp::ENTRY),
];

/// Each creating entry succeeded as often as its destroying entry did.
fn assert_nothing_leaks(watch: &Watch) {
    for (made, unmade) in PAIRS {
        let (made, unmade) = (watch.of(made), watch.of(unmade));
        assert_eq!(
            made.succeeded, unmade.succeeded,
            "{made:?} against {unmade:?}"
        );
    }
}

#[test]
fn each_object_goes_after_its_children_whatever_the_drop_order() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(domain) = Domain::open(&w, 0) else {
        return;
    };
    watch.reset();
    {
        let channel = domain.channel();
        let cq = domain.cq(Some(&channel));
        let qp = Qp::new(&domain.verbs, domain.qp_spec(&cq)).expect("a queue pair");
        // What each records as it is made is what the library holds.
        // SAFETY: (the three reads) each owner's object is live.
        let raw = unsafe { channel.as_ptr().read() };
        assert_eq!(
            (channel.as_fd().as_raw_fd(), channel.device().context()),
            (raw.fd, domain.context())
        );
        assert_eq!(raw.refcnt, 1, "one queue is attached");
        // SAFETY: as above.
        let raw = unsafe { cq.as_ptr().read() };
        assert_eq!(
            (raw.channel, raw.context),
            (channel.as_ptr(), domain.context().as_ptr())
        );
        assert!(cq.cqe() >= 16 && cq.context() == domain.context(), "{cq:?}");
        // SAFETY: as above.
        let raw = unsafe { qp.as_ptr().read() };
        assert_eq!(
            (raw.qp_num, raw.send_cq, raw.recv_cq),
            (qp.qp_num(), cq.as_ptr(), cq.as_ptr())
        );
        assert_eq!(
            (raw.state, raw.qp_type),
            (abi::ibv_qp_state::RESET, abi::ibv_qp_type::RC)
        );
        assert!(
            qp.cap().max_send_wr >= 4 && qp.pd().as_non_null() == domain.pd.as_non_null(),
            "{qp:?}"
        );
        assert_eq!(
            (channel.counts(), cq.counts()),
            (2, 3),
            "the queue holds one of the channel; the pair one of each of its queues"
        );
        // Parents first: each stays until its last child is gone.
        drop(channel);
        drop(cq);
        assert_eq!(
            watch.of(ibv_destroy_cq::ENTRY).succeeded,
            0,
            "the pair holds it"
        );
        drop(qp);
    }
    for (made, unmade) in PAIRS {
        assert_eq!(
            (watch.of(made), watch.of(unmade)),
            (Seen::ONCE, Seen::ONCE),
            "{made}"
        );
    }
    let order: Vec<_> = watch.order().into_iter().map(|(entry, _)| entry).collect();
    assert_eq!(
        order,
        [
            ibv_create_comp_channel::ENTRY,
            ibv_create_cq::ENTRY,
            ibv_create_qp::ENTRY,
            ibv_destroy_qp::ENTRY,
            ibv_destroy_cq::ENTRY,
            ibv_destroy_comp_channel::ENTRY,
        ]
    );
}

#[test]
fn a_refused_creation_gives_the_spec_back() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(domain) = Domain::open(&w, 0) else {
        return;
    };
    let channel = domain.channel();
    let cq = domain.cq(Some(&channel));
    watch.reset();
    for (code, number) in ibv_create_comp_channel::CODES {
        watch.refuse_next(ibv_create_comp_channel::ENTRY, code);
        let refused = CompChannel::new(&domain.verbs, domain.pd.device()).expect_err("refused");
        assert_eq!(
            refused.to_string(),
            "ibverbs.ibv_create_comp_channel failed"
        );
        assert_eq!(refused.error().raw_os_error(), Some(number.get()), "{code}");
        assert_eq!(
            refused.to_string(),
            "ibverbs.ibv_create_comp_channel failed"
        );
        assert_eq!(refused.into_spec().context(), domain.context());
    }
    for (code, number) in ibv_create_cq::CODES {
        watch.refuse_next(ibv_create_cq::ENTRY, code);
        let refused = Cq::new(&domain.verbs, domain.cq_spec(Some(&channel))).expect_err("refused");
        assert_eq!(refused.error().raw_os_error(), Some(number.get()), "{code}");
        let (spec, _) = refused.into_parts();
        assert_eq!(
            (spec.cqe, spec.channel.map(CompChannel::as_ptr)),
            (16, Some(channel.as_ptr()))
        );
    }
    for (code, number) in ibv_create_qp::CODES {
        watch.refuse_next(ibv_create_qp::ENTRY, code);
        let refused = Qp::new(&domain.verbs, domain.qp_spec(&cq)).expect_err("refused");
        assert_eq!(refused.error().raw_os_error(), Some(number.get()), "{code}");
        let spec = refused.into_spec();
        assert_eq!(
            (
                spec.pd.as_non_null(),
                spec.send_cq.as_ptr(),
                spec.cap.max_send_wr
            ),
            (domain.pd.as_non_null(), cq.as_ptr(), 4)
        );
    }
    // Six refusals, and the library was never called.
    assert_eq!(watch.refused(), 6);
    for (made, unmade) in PAIRS {
        assert_eq!(
            watch.of(made).succeeded + watch.of(made).failed,
            0,
            "{made}"
        );
        assert_eq!(watch.of(unmade), Seen::default(), "{unmade}");
    }
}

#[test]
fn a_spec_that_cannot_be_made_is_refused_before_the_library_is_called() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(domain) = Domain::open(&w, 0) else {
        return;
    };
    let channel = domain.channel();
    watch.reset();
    let einval = Some(libc::EINVAL);
    for cqe in [0, u32::MAX] {
        let spec = CqSpec {
            cqe,
            ..domain.cq_spec(None)
        };
        let refused = Cq::new(&domain.verbs, spec).expect_err("no such count");
        assert_eq!(refused.error().raw_os_error(), einval, "{cqe} entries");
        assert_eq!(refused.into_spec().cqe, cqe);
    }
    // Another device's channel, and another device's queue: where the host has a second.
    if let Some(other) = Domain::open(&w, 1) {
        watch.reset();
        let spec = CqSpec {
            device: other.pd.device(),
            ..domain.cq_spec(Some(&channel))
        };
        let refused = Cq::new(&other.verbs, spec).expect_err("another device's");
        assert_eq!(refused.error().raw_os_error(), einval);
        let cq = other.cq(None);
        let refused = Qp::new(&domain.verbs, domain.qp_spec(&cq)).expect_err("another device's");
        assert_eq!(refused.error().raw_os_error(), einval);
        assert_eq!(refused.to_string(), "ibverbs.ibv_create_qp failed");
        drop(cq);
        drop(other);
        // Another device's shared receive queue: the kernel would look its number up among
        // this device's queues and attach whichever has it. Made on the first other device
        // that makes one (an E810 makes none).
        let count = common::devices(&domain.verbs).len();
        let found = (1..count).find_map(|index| {
            let other = Domain::open(&w, index)?;
            let spec = SrqSpec {
                pd: &other.pd,
                attr: abi::ibv_srq_attr {
                    max_wr: 4,
                    max_sge: 1,
                    srq_limit: 0,
                },
                srq_context: ptr::null_mut(),
            };
            Srq::new(&other.verbs, spec).ok()
        });
        let Some(foreign) = found else {
            println!("qp: no other device makes a shared receive queue: that refusal not compared");
            return;
        };
        let own = domain.cq(None);
        let spec = QpSpec {
            srq: Some(&foreign),
            ..domain.qp_spec(&own)
        };
        let refused = Qp::new(&domain.verbs, spec).expect_err("another device's");
        assert_eq!(refused.error().raw_os_error(), einval);
        assert_eq!(
            refused.into_spec().srq.map(Srq::as_ptr),
            Some(foreign.as_ptr())
        );
        drop(own);
        drop(foreign);
        assert_eq!(
            watch.of(ibv_create_cq::ENTRY).succeeded,
            2,
            "the two queues made on purpose"
        );
    }
    assert_eq!(
        watch.of(ibv_create_qp::ENTRY),
        Seen::default(),
        "nothing was asked"
    );
    assert_eq!(watch.refused(), 0);
}

#[test]
fn a_refused_destroy_gives_the_owner_back_and_its_drop_still_destroys() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(domain) = Domain::open(&w, 0) else {
        return;
    };
    watch.reset();
    // A queue pair, asked to go and refused, comes back live; its drop is then refused the
    // same way by the test, and runs all the same.
    {
        let cq = domain.cq(None);
        let qp = Qp::new(&domain.verbs, domain.qp_spec(&cq)).expect("a queue pair");
        // A parent asked to go while a child holds it is refused, and no call is made.
        let held = cq.destroy().expect_err("the pair holds a count");
        assert_eq!(held.error().raw_os_error(), Some(libc::EBUSY));
        assert_eq!(watch.of(ibv_destroy_cq::ENTRY), Seen::default());
        let cq = held.into_owner();
        let number = qp.qp_num();
        watch.refuse(ibv_destroy_qp::ENTRY, "EBUSY");
        let refused = qp.destroy().expect_err("refused");
        assert_eq!(refused.error().raw_os_error(), Some(libc::EBUSY));
        assert_eq!(refused.to_string(), "ibverbs.ibv_destroy_qp failed");
        let qp = refused.into_owner();
        // SAFETY: the pair is live: the refused destroy never reached the library.
        assert_eq!(unsafe { qp.as_ptr().read() }.qp_num, number);
        drop(qp);
        let seen = watch.of(ibv_destroy_qp::ENTRY);
        assert_eq!((seen.refused, seen.succeeded), (1, 1), "{seen:?}");

        watch.refuse_next(ibv_destroy_cq::ENTRY, "EBUSY");
        let (cq, why) = cq.destroy().expect_err("refused").into_parts();
        assert_eq!(why.raw_os_error(), Some(libc::EBUSY));
        cq.destroy().expect("asked again");
    }
    {
        let channel = domain.channel();
        watch.refuse_next(ibv_destroy_comp_channel::ENTRY, "EBUSY");
        let channel = channel.destroy().expect_err("refused").into_owner();
        channel.destroy().expect("asked again");
    }
    assert_nothing_leaks(&watch);
    assert_eq!(watch.refused(), 3);
}

#[test]
fn the_library_keeps_a_queue_a_pair_still_names() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    // On every device the host lists: what a failed destroy leaves is the provider's.
    let Some(first) = Domain::open(&w, 0) else {
        return;
    };
    let devices = common::devices(&first.verbs).len();
    drop(first);
    for index in 0..devices {
        let domain = Domain::open(&w, index).expect("a device the host lists");
        a_queue_a_pair_names_is_kept(&watch, &domain, index);
    }
}

/// One device's part of the test above.
fn a_queue_a_pair_names_is_kept<W: World>(watch: &Watch, domain: &Domain<W>, index: usize) {
    let cq = domain.cq(None);
    // A queue pair made beside the owners, which holds no count of the queue.
    let spec = domain.qp_spec(&cq);
    let mut init = abi::ibv_qp_init_attr {
        send_cq: cq.as_ptr(),
        recv_cq: cq.as_ptr(),
        cap: spec.cap,
        qp_type: spec.qp_type,
        ..Default::default()
    };
    // SAFETY: the domain and the queue are live; the pair is destroyed once, below.
    let raw = unsafe {
        domain
            .verbs
            .ibv_create_qp(domain.pd.as_non_null().as_ptr(), &raw mut init)
    };
    assert!(!raw.is_null(), "ibv_create_qp: errno {}", errno());
    watch.reset();
    let kept = cq.destroy().expect_err("a queue pair names the queue");
    assert_eq!(
        kept.error().raw_os_error(),
        Some(libc::EBUSY),
        "the failure the row lists, on device {index}"
    );
    let seen = watch.of(ibv_destroy_cq::ENTRY);
    assert_eq!(
        (seen.failed, seen.refused, seen.code),
        (1, 0, Some(libc::EBUSY))
    );
    // SAFETY: the pair is live and is not used again.
    assert_eq!(unsafe { domain.verbs.always().ibv_destroy_qp(raw) }, 0);
    kept.into_owner()
        .destroy()
        .expect("nothing names the queue now");
}

#[test]
fn the_library_keeps_a_channel_a_queue_is_still_attached_to() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(domain) = Domain::open(&w, 0) else {
        return;
    };
    let channel = domain.channel();
    // A queue made beside the owners, which holds no count of the channel.
    // SAFETY: the context and the channel are live; the queue is destroyed once, below.
    let raw = unsafe {
        domain.verbs.ibv_create_cq(
            domain.context().as_ptr(),
            4,
            ptr::null_mut(),
            channel.as_ptr(),
            0,
        )
    };
    assert!(!raw.is_null(), "ibv_create_cq: errno {}", errno());
    watch.reset();
    let kept = channel.destroy().expect_err("a queue is attached");
    assert_eq!(kept.error().raw_os_error(), Some(libc::EBUSY));
    let seen = watch.of(ibv_destroy_comp_channel::ENTRY);
    assert_eq!(
        (seen.failed, seen.refused, seen.code),
        (1, 0, Some(libc::EBUSY))
    );
    // SAFETY: the queue is live and is not used again.
    assert_eq!(unsafe { domain.verbs.always().ibv_destroy_cq(raw) }, 0);
    kept.into_owner()
        .destroy()
        .expect("nothing is attached to the channel now");
}

#[test]
fn another_thread_drops_what_this_one_made() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(domain) = Domain::open(&w, 0) else {
        return;
    };
    watch.reset();
    let channel = domain.channel();
    let cq = domain.cq(Some(&channel));
    let qp = Qp::new(&domain.verbs, domain.qp_spec(&cq)).expect("a queue pair");
    std::thread::scope(|threads| {
        let read = threads.spawn(|| (qp.qp_num(), cq.cqe(), channel.as_fd().as_raw_fd()));
        let (number, cqe, fd) = read.join().expect("the thread reads");
        assert!(number != 0 && cqe >= 16 && fd >= 0);
    });
    std::thread::scope(|threads| {
        threads.spawn(move || drop(qp));
    });
    drop(cq);
    drop(channel);
    assert_nothing_leaks(&watch);
    assert_eq!(watch.of(ibv_destroy_qp::ENTRY), Seen::ONCE);
}
