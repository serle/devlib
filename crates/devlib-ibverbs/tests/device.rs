//! `Device` and `Pd` on the real library, in a world whose observer is told every call: a
//! device is opened by name and closed when its last count is dropped; a name the host does not
//! list is `ENODEV`; a domain is freed when its last count is dropped, and one with a
//! registration still in it is refused (`EBUSY`, no call made) and comes back whole; a refused
//! allocation gives the device back.
//!
//! It opens every device and makes a domain and a registration on each; it sends nothing.
//! Where the library or a device is absent, each test says so and passes.

mod common;

use core::ptr::NonNull;
use devlib::LoadError;
use devlib::test_util::{Seen, Watch, absent};

use devlib_ibverbs::{
    Device, Mr, MrSpec, Pd, Range, abi, ibv_alloc_pd, ibv_close_device, ibv_dealloc_pd,
};
use worldports::{Call, World};
use worldports_host::observed;

/// What the owners need.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:device" = devlib::Version::node("IBVERBS_1.1")))]
struct Owners {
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

type Bound<W> = devlib_ibverbs::Bound<W, &'static Owners>;

/// The library, bound in `w`, and the devices the host lists; `None`, said once, where either
/// is absent.
fn verbs<W: World>(w: &W) -> Option<(Bound<W>, Vec<String>)> {
    let verbs = loop {
        match Owners::resolve(w) {
            Ok(verbs) => break verbs,
            // Another test's thread is binding the library in the same world: asked again.
            Err(LoadError::NotYet { .. }) => std::thread::yield_now(),
            Err(LoadError::NotOffered { symbol: None, .. }) => {
                absent("libibverbs.so.1 is not installed");
                return None;
            }
            Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
        }
    };
    let devices = common::devices(&verbs);
    if devices.is_empty() {
        absent("no RDMA device is listed");
        return None;
    }
    Some((verbs, devices))
}

#[test]
fn a_device_opens_by_name_and_its_domain_keeps_it_open_whatever_the_drop_order() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some((verbs, devices)) = verbs(&w) else {
        return;
    };
    for name in &devices {
        let device = Device::open(&verbs, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        let pd = Pd::new(&verbs, &device).unwrap_or_else(|e| panic!("{name}: {e}"));
        // The domain is the device's: its context field names the open context.
        // SAFETY: the domain is live, and the projection stays inside it.
        let of = unsafe { &raw const (*pd.as_non_null().as_ptr()).context };
        // SAFETY: as above; the library never writes the field.
        let of = unsafe { of.read() };
        assert_eq!(of, device.context().as_ptr(), "{name}");
        assert_eq!(device.counts(), 2, "the domain holds a count");
        watch.reset();
        drop(device);
        assert_eq!(
            watch.of(ibv_close_device::ENTRY).succeeded,
            0,
            "{name}: still held"
        );
        drop(pd);
        assert_eq!(
            watch.of(ibv_dealloc_pd::ENTRY).succeeded,
            1,
            "{name}: freed once"
        );
        assert_eq!(
            watch.of(ibv_close_device::ENTRY).succeeded,
            1,
            "{name}: closed once"
        );
    }
    let device = Device::open(&verbs, &devices[0]).expect("opens");
    let pd = Pd::new(&verbs, &device).expect("a domain");
    let refused = device.close().expect_err("the domain holds a count");
    assert_eq!(refused.error().raw_os_error(), Some(libc::EBUSY));
    let device = refused.into_owner();
    drop(pd);
    device.close().expect("closes");
    let pd = Pd::open(&verbs, &devices[0]).expect("a domain, with its device");
    assert_eq!(pd.device().counts(), 1);
    pd.destroy().expect("frees, then closes");
}

#[test]
fn a_name_the_host_does_not_list_is_no_device() {
    let Some((verbs, _)) = verbs(&worldports_host::Host) else {
        return;
    };
    let refused = Device::open(&verbs, "no-such-device").expect_err("not listed");
    assert_eq!(refused.error().raw_os_error(), Some(libc::ENODEV));
    assert_eq!(refused.into_spec(), "no-such-device");
}

#[test]
fn a_domain_with_a_registration_in_it_is_refused_and_comes_back_whole() {
    let Some((verbs, devices)) = verbs(&worldports_host::Host) else {
        return;
    };
    let device = Device::open(&verbs, &devices[0]).expect("opens");
    let pd = Pd::new(&verbs, &device).expect("a domain");
    let memory = vec![0_u64; 512].into_boxed_slice();
    let spec = MrSpec {
        pd: &pd,
        range: Range::Host {
            addr: NonNull::from(&*memory).cast(),
            len: 4096,
        },
        access: abi::ibv_access_flags::LOCAL_WRITE,
        iova: None,
    };
    // SAFETY: `memory` outlives the registration.
    let mr: Mr<_> = unsafe { Mr::register(&verbs, spec) }.expect("a page registers");
    let refused = pd.destroy().expect_err("a registration is still in it");
    assert_eq!(refused.error().raw_os_error(), Some(libc::EBUSY));
    let pd = refused.into_owner();
    drop(mr);
    pd.destroy().expect("empty now");
}

#[test]
fn a_refused_allocation_gives_the_device_back() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some((verbs, devices)) = verbs(&w) else {
        return;
    };
    let device = Device::open(&verbs, &devices[0]).expect("opens");
    watch.refuse_next(ibv_alloc_pd::ENTRY, "ENOMEM");
    let refused = Pd::new(&verbs, &device).expect_err("refused");
    assert_eq!(refused.error().raw_os_error(), Some(libc::ENOMEM));
    assert!(core::ptr::eq(refused.into_spec(), &raw const device));
    assert_eq!(watch.of(ibv_alloc_pd::ENTRY), Seen::REFUSED);
}
