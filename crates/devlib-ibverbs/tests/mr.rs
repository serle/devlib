//! `Mr` on the real library, in a world whose observer is told every call: a registration
//! names a range the test keeps, holds a count of its domain, gives the spec back when refused,
//! and deregisters in its drop whatever a test asked of the call before.
//!
//! It opens a device and pins a few pages; it sends nothing and changes nothing on a card.
//! Where the library or a device is absent, each test says so and passes.

mod common;

use core::ptr::NonNull;
use core::sync::atomic::{AtomicU32, Ordering};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use devlib::LoadError;
use devlib::test_util::Watch;
use devlib_ibverbs::{CreateError, Mr, MrSpec, Pd, Range, ReadOnly, abi};
use worldports::{Verdict, World};
use worldports_host::{Ended, Observer, TypedCall, observed};

/// What a registration needs, and what opens the device it is made on.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:verbs" = devlib::Version::node("IBVERBS_1.1")))]
struct Registration {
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
}

type Bound<W> = devlib_ibverbs::Bound<W, &'static Registration>;

/// The first device, open, with one protection domain.
struct Domain<W: World> {
    verbs: Bound<W>,
    pd: Pd<W>,
}

impl<W: World> Domain<W> {
    /// `None`, said once, where this machine has no libibverbs or lists no device.
    fn open(w: &W) -> Option<Self> {
        let verbs = match Registration::resolve(w) {
            Ok(verbs) => verbs,
            Err(LoadError::NotOffered { symbol: None, .. }) => {
                return absent("libibverbs.so.1 is not installed");
            }
            Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
        };
        let Some(first) = common::devices(&verbs).into_iter().next() else {
            return absent("no RDMA device is listed");
        };
        let pd = Pd::open(&verbs, &first).expect("a domain on the first device");
        Some(Self { verbs, pd })
    }

    /// Registers `memory` for the card to read and write.
    fn register<'a>(&'a self, memory: &'a [u64]) -> Result<Mr<W>, CreateError<MrSpec<'a, W>>> {
        // SAFETY: every test keeps its memory until the `Mr` is gone.
        unsafe { Mr::register(&self.verbs, self.spec(memory, WRITE)) }
    }

    fn spec<'a>(&'a self, memory: &'a [u64], access: abi::ibv_access_flags) -> MrSpec<'a, W> {
        MrSpec {
            pd: &self.pd,
            range: host(memory),
            access,
            iova: None,
        }
    }
}

/// The range of `memory`'s bytes.
fn host(memory: &[u64]) -> Range<'static> {
    Range::Host {
        addr: NonNull::from(memory).cast(),
        len: size_of_val(memory),
    }
}

/// Says what a test skipped, and answers nothing.
fn absent<T>(what: &str) -> Option<T> {
    devlib::test_util::absent(what);
    None
}

/// A page of words, each holding its own index.
fn page() -> Box<[u64]> {
    (0..512).collect()
}

const WRITE: abi::ibv_access_flags = abi::ibv_access_flags::LOCAL_WRITE;

#[test]
fn a_registration_names_the_range_and_holds_its_domain() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(domain) = Domain::open(&w) else {
        return;
    };
    let memory = page();
    let start = memory.as_ptr().addr() as u64;
    let mr = domain.register(&memory).expect("one page");
    assert_eq!((mr.iova(), mr.len().get()), (start, 4096));
    assert_eq!(mr.pd().as_non_null(), domain.pd.as_non_null());
    assert_eq!(
        domain.pd.counts(),
        2,
        "the registration holds a count of its domain"
    );
    assert_ne!(mr.lkey(), 0);
    assert_eq!(mr.number(), mr.as_ptr().addr() as u64);
    assert_eq!(mr.addr().map(|a| a.addr().get() as u64), Some(start));
    assert!(format!("{mr:?}").starts_with("Mr { iova: "), "{mr:?}");
    mr.deregister().expect("deregistered");
    assert_eq!(domain.pd.counts(), 1);
    assert!(memory.iter().copied().eq(0..512), "its words as they were");
    assert_eq!(
        (
            watch.of("ibverbs.ibv_reg_mr").succeeded,
            watch.of("ibverbs.ibv_dereg_mr").succeeded
        ),
        (1, 1)
    );
}

#[test]
fn a_drop_deregisters_and_a_domain_dropped_first_waits_for_its_registration() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(Domain { verbs, pd }) = Domain::open(&w) else {
        return;
    };
    let memory = page();
    let spec = MrSpec {
        pd: &pd,
        range: host(&memory),
        access: WRITE,
        iova: None,
    };
    // SAFETY: `memory` outlives the registration.
    let mr: Mr<_> = unsafe { Mr::register(&verbs, spec) }.expect("one page");
    drop(pd);
    assert_eq!(
        watch.of("ibverbs.ibv_dealloc_pd").succeeded,
        0,
        "the registration holds it"
    );
    drop(mr);
    assert_eq!(watch.of("ibverbs.ibv_dereg_mr").succeeded, 1);
    assert_eq!(
        watch.of("ibverbs.ibv_dealloc_pd").succeeded,
        1,
        "after its last child"
    );
    assert_eq!(watch.of("ibverbs.ibv_close_device").succeeded, 1);
}

#[test]
fn a_refused_registration_gives_the_spec_back() {
    for (code, number) in [("ENOMEM", 12), ("EIO", 5)] {
        let watch = Watch::family("ibverbs");
        watch.refuse("ibverbs.ibv_reg_mr", code);
        let w = observed! { observer: watch.clone() };
        let Some(domain) = Domain::open(&w) else {
            return;
        };
        let memory = page();
        let refused = domain
            .register(&memory)
            .expect_err("the observer refuses the call");
        assert_eq!(refused.to_string(), "ibverbs.ibv_reg_mr failed");
        let (spec, error) = refused.into_parts();
        assert_eq!(error.raw_os_error(), Some(number), "{code}");
        assert_eq!(spec.range.len(), 4096, "the range came back");
        assert_eq!(watch.refused(), 1);
        assert_eq!(
            (
                watch.of("ibverbs.ibv_reg_mr").succeeded,
                watch.of("ibverbs.ibv_dereg_mr").succeeded
            ),
            (0, 0),
            "nothing was registered, so nothing is deregistered"
        );
    }
}

#[test]
fn a_refused_deregistration_gives_the_registration_back_and_its_drop_still_deregisters() {
    let watch = Watch::family("ibverbs");
    watch.refuse("ibverbs.ibv_dereg_mr", "EBUSY");
    let w = observed! { observer: watch.clone() };
    let Some(domain) = Domain::open(&w) else {
        return;
    };
    let memory = page();
    let mr = domain.register(&memory).expect("one page");
    let lkey = mr.lkey();
    let refused = mr.deregister().expect_err("the observer refuses the call");
    assert_eq!(refused.error().raw_os_error(), Some(16), "EBUSY");
    assert_eq!(
        watch.of("ibverbs.ibv_dereg_mr").succeeded,
        0,
        "still registered"
    );
    let mr = refused.into_owner();
    assert_eq!(mr.lkey(), lkey);
    // The drop's call is told to the world and always made.
    drop(mr);
    assert_eq!(
        (watch.refused(), watch.of("ibverbs.ibv_dereg_mr").succeeded),
        (1, 1)
    );
}

#[test]
fn a_spec_that_cannot_register_is_refused_before_the_library_is_called() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(domain) = Domain::open(&w) else {
        return;
    };
    let empty: Box<[u64]> = Box::new([]);
    let refused = domain.register(&empty).expect_err("no bytes");
    assert_eq!(refused.error().raw_os_error(), Some(22), "EINVAL");
    let memory = page();
    // SAFETY: no `Mr` is made.
    let refused =
        unsafe { Mr::<_, ReadOnly>::register(&domain.verbs, domain.spec(&memory, WRITE)) }
            .expect_err("a read-only registration grants no write");
    assert_eq!(refused.error().raw_os_error(), Some(22), "EINVAL");
    let past_the_end = MrSpec {
        iova: Some(u64::MAX - 4094),
        ..domain.spec(&memory, WRITE)
    };
    // SAFETY: as above.
    let refused = unsafe { Mr::<_>::register(&domain.verbs, past_the_end) }
        .map(|mr: Mr<_>| mr)
        .expect_err("no such range");
    assert_eq!(refused.error().raw_os_error(), Some(22), "EINVAL");
    assert_eq!(
        watch.of("ibverbs.ibv_reg_mr").succeeded + watch.of("ibverbs.ibv_reg_mr_iova2").succeeded,
        0
    );
}

#[test]
fn an_iova_picks_the_newer_call_and_a_fresh_high_iova_registers() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(domain) = Domain::open(&w) else {
        return;
    };
    let memory = page();
    let offset = memory.as_ptr().addr() as u64 % 4096;
    // The kernel wants the iova and the address to share their offset in a page; a layer
    // above picks fresh iovas at or above 2^63, never zero-based.
    for iova in [0x10_0000 + offset, (1 << 63) + offset] {
        let at = MrSpec {
            iova: Some(iova),
            ..domain.spec(&memory, abi::ibv_access_flags::empty())
        };
        // SAFETY: `memory` outlives the registration.
        let mr = unsafe { Mr::<_, ReadOnly>::register(&domain.verbs, at) }.expect("one page");
        assert_eq!(mr.iova(), iova);
        mr.deregister().expect("deregistered");
    }
    assert_eq!(
        (
            watch.of("ibverbs.ibv_reg_mr").succeeded,
            watch.of("ibverbs.ibv_reg_mr_iova2").succeeded
        ),
        (0, 2)
    );
}

#[test]
fn threads_read_one_registration_at_once_and_another_thread_drops_it() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(domain) = Domain::open(&w) else {
        return;
    };
    let memory = page();
    let spec = domain.spec(&memory, abi::ibv_access_flags::empty());
    // SAFETY: `memory` outlives the registration.
    let mr = unsafe { Mr::<_, ReadOnly>::register(&domain.verbs, spec) }.expect("one page");
    let key = mr.lkey();
    // `Sync`: four threads hold `&Mr` at once, and each reads the keys.
    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(|| {
                assert_eq!((mr.lkey(), mr.len().get()), (key, 4096));
            });
        }
    });
    // `Send`: the thread that drops it is not the one that registered it.
    std::thread::scope(|threads| {
        threads.spawn(move || drop(mr));
    });
    assert_eq!(watch.of("ibverbs.ibv_dereg_mr").succeeded, 1);
}

/// Asks that every `ibv_reg_mr` be made and then reported to its caller as `ENOMEM`, and
/// counts the registrations the library really made.
#[derive(Default)]
struct MadeThenFailed {
    registered: AtomicU32,
}

impl Observer for MadeThenFailed {
    fn enter(&self, call: &TypedCall<'_>) -> Verdict {
        if call.entry() == "ibverbs.ibv_reg_mr" {
            Verdict::RunThenReport(devlib_ibverbs::codes::ENOMEM)
        } else {
            Verdict::Run
        }
    }

    fn leave(&self, call: &TypedCall<'_>, end: Ended) {
        if call.entry() == "ibverbs.ibv_reg_mr" && matches!(end, Ended::Ok) {
            self.registered.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// `Mr::register` hands the spec back when the answer says the library refused, and its caller
/// then frees the memory. Were a registration made and then reported as refused, that would free
/// memory the card may still reach. The
/// row's `moves_ownership: true` is what forbids the report, and this is its test.
#[test]
fn a_registration_is_never_made_and_then_reported_as_failed() {
    let watch = Arc::new(MadeThenFailed::default());
    let w = observed! { observer: watch.clone() };
    let Some(domain) = Domain::open(&w) else {
        return;
    };
    let memory = page();
    let refused = catch_unwind(AssertUnwindSafe(|| domain.register(&memory).is_ok()));
    let message = match refused {
        Ok(registered) => panic!("the report was allowed (registered: {registered})"),
        Err(payload) => payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_default(),
    };
    assert!(message.contains("moves ownership"), "{message}");
    assert_eq!(
        watch.registered.load(Ordering::Relaxed),
        0,
        "the library was never asked"
    );
}
