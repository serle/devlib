//! A device's asynchronous events, taken through the owner: `Device::async_fd` polled through
//! the world (`os.poll` on a `LibraryFd`) and `Device::next_async_event`, on every RDMA device
//! the host lists. The event is one the device raises alone, with no peer: a queue pair on a
//! shared receive queue, moved to the error state, reports that it took its last request
//! (`QP_LAST_WQE_REACHED`). A device with no shared receive queues (an E810) says so: there the
//! empty file alone is checked. Where libibverbs or a device is absent, the test says so and
//! passes.
//!
//! With the feature `test_hw` and `DEVLIB_ASYNC_DEVICE` naming a device, a second test takes
//! every event the device raises for `DEVLIB_ASYNC_SECONDS` (default 10) while someone takes
//! its port's link down and up, and prints each, a kind this crate does not name included.

mod common;

use core::ptr::null_mut;
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use devlib::LoadError;
use devlib::test_util::{Seen, Watch, absent};
use devlib_ibverbs::{
    AsyncEvent, Concerns, Cq, CqSpec, Device, Pd, Qp, QpSpec, Srq, SrqSpec, abi,
    ibv_ack_async_event, ibv_get_async_event,
};
use worldports::{Call, Interest, LibraryFd, Os, PollEntry, Readiness, World};
use worldports_host::observed;

#[devlib::table(library = devlib_ibverbs::Ibverbs)]
struct Verbs {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
    ibv_alloc_pd: _,
    ibv_dealloc_pd: _,
    ibv_create_cq: _,
    ibv_destroy_cq: _,
    ibv_create_srq: _,
    ibv_destroy_srq: _,
    ibv_create_qp: _,
    ibv_modify_qp: _,
    ibv_destroy_qp: _,
    ibv_get_async_event: _,
    ibv_ack_async_event: _,
}

type Bound<W> = devlib_ibverbs::Bound<W, &'static Verbs>;

/// No wait here is longer.
const LIMIT: Duration = Duration::from_secs(2);

/// Whether the world's poll finds an event waiting on the device's file.
fn waits<W: World>(w: &W, device: &Device<W>) -> bool {
    // SAFETY: the device is open for the whole of this function.
    let fd = unsafe { LibraryFd::borrow_raw(device.async_fd().as_raw_fd()) };
    let mut entries = [PollEntry::new(&fd, Interest::READABLE)];
    let ready = w.os().poll(&mut entries).expect("the file is polled");
    assert_eq!(
        ready.is_some(),
        entries[0].readiness.contains(Readiness::READABLE)
    );
    ready.is_some()
}

/// A pair on a shared receive queue moved to the error state, and the event that follows.
fn last_request<W: World>(w: &W, verbs: &Bound<W>, device: &Device<W>, name: &str) -> String {
    let pd = Pd::new(verbs, device).expect("a domain");
    let spec = SrqSpec {
        pd: &pd,
        attr: abi::ibv_srq_attr {
            max_wr: 4,
            max_sge: 1,
            srq_limit: 0,
        },
        srq_context: null_mut(),
    };
    let srq = match Srq::new(verbs, spec) {
        Ok(srq) => srq,
        Err(e) => {
            return format!(
                "no shared receive queue ({}): the empty file alone",
                e.error()
            );
        }
    };
    let spec = CqSpec {
        device,
        cqe: 16,
        channel: None,
        comp_vector: 0,
        cq_context: null_mut(),
    };
    let cq = Cq::new(verbs, spec).expect("a completion queue");
    let spec = QpSpec {
        pd: &pd,
        send_cq: &cq,
        recv_cq: &cq,
        srq: Some(&srq),
        cap: abi::ibv_qp_cap {
            max_send_wr: 4,
            max_recv_wr: 0,
            max_send_sge: 1,
            max_recv_sge: 0,
            max_inline_data: 0,
        },
        qp_type: abi::ibv_qp_type::RC,
        sq_sig_all: true,
        qp_context: null_mut(),
    };
    let qp = Qp::new(verbs, spec).expect("a queue pair");
    let to = |qp_state, more: abi::ibv_qp_attr_mask| {
        let mut attr = abi::ibv_qp_attr {
            qp_state,
            port_num: 1,
            ..Default::default()
        };
        let which = (abi::ibv_qp_attr_mask::STATE | more).bits().cast_signed();
        // SAFETY: the pair is live, and `attr` is valid for the read.
        let code = unsafe { verbs.ibv_modify_qp(qp.as_ptr(), &raw mut attr, which) };
        assert_eq!(code, 0, "{name}: to {qp_state:?}");
    };
    to(
        abi::ibv_qp_state::INIT,
        abi::ibv_qp_attr_mask::PKEY_INDEX
            | abi::ibv_qp_attr_mask::PORT
            | abi::ibv_qp_attr_mask::ACCESS_FLAGS,
    );
    assert!(!waits(w, device), "{name}: nothing yet");
    let asked = Instant::now();
    to(abi::ibv_qp_state::ERR, abi::ibv_qp_attr_mask::STATE);
    while !waits(w, device) {
        assert!(asked.elapsed() < LIMIT, "{name}: no event in {LIMIT:?}");
    }
    let took = asked.elapsed();
    let event = device
        .next_async_event(verbs)
        .expect("the file is read")
        .expect("the poll said one waits");
    assert!(
        matches!(
            event,
            AsyncEvent {
                kind: abi::ibv_event_type::QP_LAST_WQE_REACHED,
                concerns: Concerns::Qp(of),
                ..
            } if of == qp.as_ptr()
        ),
        "{name}: {event:?}"
    );
    assert!(!waits(w, device), "{name}: taken");
    // An event not acknowledged would hold this for good.
    qp.destroy().expect("nothing is owed");
    format!(
        "{:?} of the pair, {took:?} after its move to the error state",
        event.kind
    )
}

#[test]
fn a_devices_events_are_polled_through_the_world_and_taken_one_at_a_time() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let verbs = match Verbs::resolve(&w) {
        Ok(verbs) => verbs,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libibverbs.so.1 is not installed");
        }
        Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
    };
    let names = common::devices(&verbs);
    if names.is_empty() {
        return absent("the host lists no RDMA device");
    }
    for name in &names {
        let device = Device::open(&verbs, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        watch.reset();
        // Empty, and it answers at once on a file the library opened to wait.
        assert!(!waits(&w, &device), "{name}: none waits");
        assert_eq!(device.next_async_event(&verbs).expect("read"), None);
        assert_eq!(watch.of(ibv_ack_async_event::ENTRY), Seen::default());
        // A failure that is not "none waits" is the caller's.
        watch.refuse_next(ibv_get_async_event::ENTRY, "EIO");
        let gone = device.next_async_event(&verbs).expect_err("the file fails");
        assert_eq!(gone.raw_os_error(), Some(libc::EIO));
        let said = last_request(&w, &verbs, &device, name);
        println!("async_events: {name}: {said}");
        let (taken, acknowledged) = (
            watch.of(ibv_get_async_event::ENTRY).succeeded,
            watch.of(ibv_ack_async_event::ENTRY).succeeded,
        );
        assert_eq!(taken, acknowledged, "{name}: each event taken once");
        device.close().expect("nothing is left on it");
    }
}

#[cfg(feature = "test_hw")]
#[test]
fn a_port_that_loses_its_link_says_so_on_the_devices_file() {
    let var = |name: &str| std::env::var(name).ok();
    let Some(name) = var("DEVLIB_ASYNC_DEVICE") else {
        return absent("no device named whose link is taken down (DEVLIB_ASYNC_DEVICE)");
    };
    let seconds = var("DEVLIB_ASYNC_SECONDS").map_or(10, |s| s.parse().expect("seconds"));
    let w = worldports_host::Host;
    let verbs = Verbs::resolve(&w).expect("libibverbs is installed");
    let device = Device::open(&verbs, &name).unwrap_or_else(|e| panic!("{name}: {e}"));
    let started = Instant::now();
    let mut kinds = Vec::new();
    while started.elapsed() < Duration::from_secs(seconds) {
        if !waits(&w, &device) {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        while let Some(event) = device.next_async_event(&verbs).expect("the file is read") {
            println!("async_events: {name}: {:?} {event:?}", started.elapsed());
            kinds.push(event.kind);
        }
    }
    assert!(
        kinds.contains(&abi::ibv_event_type::PORT_ERR),
        "{name}: the link went down: {kinds:?}"
    );
}
