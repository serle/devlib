//! A completion queue through its owner, [`Completions`], on every device the host lists: a
//! receive lends its registered memory, a full table and a pair of another queue hand it
//! back, a pair moved to the error state gives every request back flushed, a queue dropped
//! with requests out reclaims them, and one dropped while a pair made on it lives leaks them.
//!
//! It sends nothing: a default test. Where the library or a device is absent, it says so and
//! passes.

mod common;

use core::ptr::{self, NonNull};
use std::time::{Duration, Instant};

use devlib::LoadError;
use devlib::lease::Ended;
use devlib::lease::{Leases, Ledger, SubmitError};
use devlib::test_util::{Watch, absent};
use devlib_ibverbs::abi::{self, ibv_qp_attr_mask as mask};
use devlib_ibverbs::{
    CardBuffer, Completion, Completions, Cq, CqSpec, Mr, MrSpec, Pd, Qp, QpSpec, Range,
};
use worldports::conformance::{Booking, BookingLedger};
use worldports::{Booked, World};
use worldports_host::observed;

#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:queues" = devlib::Version::node("IBVERBS_1.5")))]
struct Verbs {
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
    ibv_destroy_qp: _,
}

/// The data path, read from an open device.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
struct Ops {
    post_send: _,
    post_recv: _,
    poll_cq: _,
}

type Bound<W> = devlib_ibverbs::Bound<W, &'static Verbs>;

/// A page of the test's, with its number; registered by the `Mr` beside it in [`Lent`], which
/// is dropped first.
struct Page {
    _memory: Box<[u64]>,
    tag: u32,
}

/// What a request lends: a registered page, the test's own number for it, and a booking that
/// checks the posting seam's order (`Booked`): marked at the post, unmarked at a refusal,
/// handed back once on the device's word.
struct Lent<W: World> {
    mr: Mr<W>,
    page: Page,
    booking: Booking,
}

// SAFETY: the registration's range is the page's own, registered while the value lives.
unsafe impl<W: World> CardBuffer for Lent<W> {
    fn sge(&self) -> abi::ibv_sge {
        self.mr.sge()
    }
    fn pd(&self) -> *mut abi::ibv_pd {
        CardBuffer::pd(&self.mr)
    }
}

// SAFETY: the booking keeps the marks; the page stays registered while the value lives.
unsafe impl<W: World> Booked for Lent<W> {
    fn mark_posted(&mut self) {
        self.booking.mark_posted();
    }
    fn unpost(&mut self) {
        self.booking.unpost();
    }
}

impl<W: World> Lent<W> {
    /// Takes the value back on the device's word: its page's number.
    fn hand_back(self) -> u32 {
        self.booking.hand_back();
        self.page.tag
    }
}

/// How many requests may be out.
const SLOTS: usize = 4;

const LIMIT: Duration = Duration::from_secs(5);

fn pair_spec<'a, W: World>(pd: &'a Pd<W>, cq: &'a Cq<W>) -> QpSpec<'a, W> {
    QpSpec {
        pd,
        send_cq: cq,
        recv_cq: cq,
        srq: None,
        cap: abi::ibv_qp_cap {
            max_send_wr: 8,
            max_recv_wr: 8,
            max_send_sge: 1,
            max_recv_sge: 1,
            max_inline_data: 0,
        },
        qp_type: abi::ibv_qp_type::RC,
        sq_sig_all: false,
        qp_context: ptr::null_mut(),
    }
}

/// Moves a pair to `state`.
fn move_to<W: World>(verbs: &Bound<W>, qp: &Qp<W>, state: abi::ibv_qp_state) {
    let mut to = abi::ibv_qp_attr {
        qp_state: state,
        port_num: 1,
        ..Default::default()
    };
    let which = if state == abi::ibv_qp_state::INIT {
        mask::STATE | mask::PKEY_INDEX | mask::PORT | mask::ACCESS_FLAGS
    } else {
        mask::STATE
    };
    // SAFETY: the pair is live and `to` is valid for the read.
    let moved =
        unsafe { verbs.ibv_modify_qp(qp.as_ptr(), &raw mut to, which.bits().cast_signed()) };
    assert_eq!(moved, 0, "ibv_modify_qp to {state:?}");
}

/// The walk on one device: what the ledger said at the end.
fn on_device<W: World>(verbs: &Bound<W>, name: &str) -> Ledger {
    let pd = Pd::open(verbs, name).expect("the device opens, with a domain");
    let pd = &pd;
    // SAFETY: the context is open (the domain holds a count of it), and the table is used
    // only while it is.
    let ops = unsafe { verbs.resolve_for::<Ops>(pd.device().context().as_ptr()) }
        .expect("a provider has every slot");
    let bookings = BookingLedger::default();
    let page = |tag: u32| -> Lent<W> {
        let memory = vec![0_u64; 512].into_boxed_slice();
        let spec = MrSpec {
            pd,
            range: Range::Host {
                addr: NonNull::from(&*memory).cast(),
                len: 4096,
            },
            access: abi::ibv_access_flags::LOCAL_WRITE,
            iova: None,
        };
        // SAFETY: the box is kept beside the registration, which is dropped first.
        let mr = unsafe { Mr::register(verbs, spec) }.expect("registered");
        Lent {
            mr,
            page: Page {
                _memory: memory,
                tag,
            },
            // SAFETY: the booking only keeps the marks; the memory the device sees is the
            // registered page beside it, covered by the registration's own promise above.
            booking: unsafe { Booking::on(&bookings, 4096) },
        }
    };
    let queue = |cqe| CqSpec {
        device: pd.device(),
        cqe,
        channel: None,
        comp_vector: 0,
        cq_context: ptr::null_mut(),
    };

    let ledger = {
        let cq = Cq::new(verbs, queue(16)).expect("a queue");
        // SAFETY: no pair names the queue yet, and every request on it goes through `done`.
        let done = unsafe { Completions::new(cq, Leases::<Lent<W>, SLOTS, Completion>::new()) };
        let qp = Qp::new(verbs, pair_spec(pd, done.cq())).expect("a pair");
        move_to(verbs, &qp, abi::ibv_qp_state::INIT);

        // Four receives: each region is the device's from here.
        for tag in 1..=4 {
            // SAFETY: `ops` was read for this device.
            unsafe { done.recv(&ops, &qp, page(tag)) }.expect("posted");
        }
        assert_eq!(done.outstanding(), 4, "{name}");
        // A fifth finds the table full, and comes back.
        // SAFETY: as above.
        match unsafe { done.recv(&ops, &qp, page(5)) } {
            Err(SubmitError::Full(lent)) if lent.page.tag == 5 => {
                assert!(
                    !lent.booking.is_posted(),
                    "{name}: a full table never marks it"
                );
            }
            other => panic!("{name}: a full table hands the region back: {other:?}"),
        }
        // A pair whose completions go to another queue is refused before the library.
        let elsewhere = Cq::new(verbs, queue(4)).expect("a second queue");
        let stranger = Qp::new(verbs, pair_spec(pd, &elsewhere)).expect("a pair");
        // SAFETY: as above.
        match unsafe { done.recv(&ops, &stranger, page(6)) } {
            Err(SubmitError::Refused { code: 22, lent }) => {
                assert_eq!(lent.page.tag, 6);
                assert!(!lent.booking.is_posted(), "{name}: refused before the post");
            }
            other => panic!("{name}: another queue's pair is refused: {other:?}"),
        }
        drop(stranger);
        drop(elsewhere);

        // Nothing has completed: no data arrives on a pair that is not connected.
        // SAFETY: as above.
        assert_eq!(unsafe { done.poll(&ops) }, Ok(0), "{name}");
        assert!(done.next().is_none());

        // The error state flushes every request into the queue: each region comes back,
        // once, with the record that says so.
        move_to(verbs, &qp, abi::ibv_qp_state::ERR);
        let until = Instant::now() + LIMIT;
        let mut back = Vec::new();
        while back.len() < 4 {
            // SAFETY: as above.
            unsafe { done.poll(&ops) }.expect("poll_cq");
            while let Some((lent, record)) = done.next() {
                assert_eq!(record.wc.status, abi::ibv_wc_status::WR_FLUSH_ERR, "{name}");
                assert_eq!(record.wc.qp_num, qp.qp_num(), "{name}");
                assert_eq!(record.ended, Ended::Flushed, "{name}: the device's flush");
                assert_eq!(lent.mr.len().get(), 4096);
                back.push(lent.hand_back());
            }
            assert!(Instant::now() < until, "{name}: flushed {back:?} of 4");
        }
        back.sort_unstable();
        assert_eq!(back, [1, 2, 3, 4], "{name}");
        assert_eq!(done.outstanding(), 0);

        // Two more on a pair that is then destroyed through the owner: the device answers
        // nothing, and the owner hands both back as flushed, so the queue's slots are free.
        let second = Qp::new(verbs, pair_spec(pd, done.cq())).expect("a pair");
        move_to(verbs, &second, abi::ibv_qp_state::INIT);
        for tag in 7..=8 {
            // SAFETY: as above.
            unsafe { done.recv(&ops, &second, page(tag)) }.expect("posted");
        }
        // One on the first pair as well: it is not the destroyed pair's, and stays out.
        let third = Qp::new(verbs, pair_spec(pd, done.cq())).expect("a pair");
        move_to(verbs, &third, abi::ibv_qp_state::INIT);
        // SAFETY: as above.
        unsafe { done.recv(&ops, &third, page(9)) }.expect("posted");
        let number = second.qp_num();
        assert_eq!(done.destroy(second).expect("destroyed"), 2, "{name}");
        // SAFETY: as above.
        let read = unsafe { done.poll(&ops) };
        assert_eq!(read, Ok(0), "{name}: a destroy answers nothing");
        let mut flushed = Vec::new();
        while let Some((lent, record)) = done.next() {
            assert_eq!(record.wc.status, abi::ibv_wc_status::WR_FLUSH_ERR, "{name}");
            assert_eq!(record.wc.qp_num, number, "{name}");
            assert_eq!(
                record.ended,
                Ended::DestroyAcked,
                "{name}: the destroy's word"
            );
            flushed.push(lent.hand_back());
        }
        flushed.sort_unstable();
        assert_eq!(flushed, [7, 8], "{name}");
        assert_eq!(done.outstanding(), 1, "{name}: the other pair's request");
        // A pair that is dropped: its number is given to the sweep.
        let number = third.qp_num();
        drop(third);
        // SAFETY: the pair of that number was destroyed by the drop above.
        assert_eq!(unsafe { done.sweep(number) }, 1, "{name}");
        assert_eq!(
            done.next().map(|(lent, _)| lent.hand_back()),
            Some(9),
            "{name}"
        );
        // Two more on the first pair, left out: the queue's drop reclaims them.
        drop(qp);
        let last = Qp::new(verbs, pair_spec(pd, done.cq())).expect("a pair");
        move_to(verbs, &last, abi::ibv_qp_state::INIT);
        for tag in 10..=11 {
            // SAFETY: as above.
            unsafe { done.recv(&ops, &last, page(tag)) }.expect("posted");
        }
        assert_eq!(done.outstanding(), 2);
        drop(last);
        let kept = done.into_cq().expect_err("two requests are out");
        // No pair lives: the close ends it, and drops what is out.
        kept.close().expect("no pair holds the queue")
    };
    // A queue dropped while a pair made on it lives: the pair holds a count of the queue, so
    // the device may still reach what is out, and the drop leaks it rather than freeing it.
    let leaked = {
        let cq = Cq::new(verbs, queue(4)).expect("a queue");
        // SAFETY: no pair names the queue yet, and every request on it goes through `done`.
        let done = unsafe { Completions::new(cq, Leases::<Lent<W>, SLOTS, Completion>::new()) };
        let qp = Qp::new(verbs, pair_spec(pd, done.cq())).expect("a pair");
        move_to(verbs, &qp, abi::ibv_qp_state::INIT);
        // SAFETY: `ops` was read for this device.
        unsafe { done.recv(&ops, &qp, page(12)) }.expect("posted");
        // A close says so rather than leak: the queue comes back while the pair lives.
        let done = done
            .close()
            .expect_err("a pair holds the queue, one request is out");
        let leaked = done.finish();
        assert_eq!(qp.recv_cq().counts(), 2, "{name}: the pair's two counts");
        drop(qp);
        leaked
    };
    assert_eq!(leaked.out, 0, "{name}: {leaked:?}");
    if Ledger::COUNTED {
        assert_eq!(leaked.abandoned, 1, "{name}: {leaked:?}");
    }
    // The seam's order: ten posts; seven handed back on the device's word (four flushed, three
    // swept); two dropped by the close, still posted; one leaked with its pair alive, never
    // dropped; none refused by the library.
    assert_eq!(
        (
            bookings.posted(),
            bookings.handed_back(),
            bookings.abandoned(),
            bookings.unposted()
        ),
        (10, 7, 2, 0),
        "{name}"
    );
    ledger
}

#[test]
fn receives_lend_their_regions_and_come_back_from_the_queue() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let verbs = match Verbs::resolve(&w) {
        Ok(verbs) => verbs,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libibverbs.so.1 is not installed");
        }
        Err(LoadError::DriverTooOld { .. }) => {
            return absent("the library is older than IBVERBS_1.5");
        }
        Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
    };
    let devices = common::devices(&verbs);
    if devices.is_empty() {
        return absent("no RDMA device is listed");
    }
    for name in &devices {
        let ledger = on_device(&verbs, name);
        assert_eq!(
            (
                ledger.out,
                ledger.stray,
                ledger.undeclared,
                ledger.refused_drops
            ),
            (0, 0, 0, 0),
            "{name}: {ledger:?}"
        );
        if Ledger::COUNTED {
            assert_eq!(
                (
                    ledger.lent,
                    ledger.returned,
                    ledger.refused_back,
                    ledger.abandoned
                ),
                (9, 7, 0, 2),
                "{name}: {ledger:?}"
            );
        }
    }
    // Every region registered was deregistered but the one a live pair could still reach: the
    // nine lent, the two handed back, and not the one leaked.
    let devices_n = u32::try_from(devices.len()).expect("a few devices");
    let registered = watch.of("ibverbs.ibv_reg_mr").succeeded;
    assert_eq!(registered, 12 * devices_n);
    assert_eq!(watch.of("ibverbs.ibv_dereg_mr").entered, 11 * devices_n);
    eprintln!(
        "completions: on {} devices ({}), 4 receives flushed back by the error state, a full \
         table and another queue's pair handed theirs back, a pair destroyed through the owner \
         gave its 2 back flushed and a dropped pair's 1 came back from the sweep, a queue \
         dropped with 2 out reclaimed both, and one dropped under a live pair leaked its 1",
        devices.len(),
        devices.join(", ")
    );
}
