//! A table of slots read from an open device on the real library: what reading it costs and
//! tells the world.
//!
//! The first test opens the first device the host lists and closes it; nothing is made on it
//! and no slot is called. The second calls the extended table's `query_device_ex` on every
//! device, and `advise_mr` where the provider has it. Where the library or a device is
//! absent, each test says so and passes.

mod common;

use devlib::LoadError;
use devlib::test_util::{Watch, absent};
use devlib_ibverbs::abi;
use worldports_host::observed;

/// The entries that find and open a device.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:devices" = devlib::Version::node("IBVERBS_1.1")))]
struct Listed {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
}

/// What the second test asks of each device, beside finding and opening it.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:devices" = devlib::Version::node("IBVERBS_1.1")))]
struct Asked {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
    ibv_query_device: _,
    ibv_alloc_pd: _,
    ibv_dealloc_pd: _,
}

/// The extended table's two later functions: every current provider answers the query, and
/// not every one takes advice.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
struct Extended {
    query_device_ex: _,
    advise_mr: Option<_>,
}

/// The data path, read from the open device.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
struct Ops {
    post_send: _,
    post_recv: _,
    post_srq_recv: _,
    poll_cq: _,
    req_notify_cq: _,
}

#[test]
fn a_table_read_from_a_device_is_that_devices_own() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let verbs = match Listed::resolve(&w) {
        Ok(verbs) => verbs,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libibverbs.so.1 is not installed");
        }
        Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
    };
    let devices = common::devices(&verbs);
    if devices.is_empty() {
        return absent("no RDMA device is listed");
    }
    let context = common::open(&verbs, &devices[0]).expect("the device opens");
    // SAFETY: (both) the context is open, and each table is used only while it is.
    let first = unsafe { verbs.resolve_for::<Ops>(context.as_ptr()) }.expect("every slot");
    // SAFETY: as above.
    let second = unsafe { verbs.resolve_for::<Ops>(context.as_ptr()) }.expect("every slot");
    // A table is the size of its entries, each one pointer, beside the world: reading it
    // allocates nothing, and reading it again calls nothing.
    assert_eq!(size_of::<Ops>(), 5 * size_of::<usize>());
    assert_eq!(size_of_val(&first), size_of::<Ops>() + size_of_val(&w));
    drop(second);
    // Each entry is the function the device itself holds in that field, and no other: the
    // header's inline functions would call exactly these.
    // SAFETY: the context is open; reading its table calls nothing.
    let table =
        unsafe { <Ops as devlib::HandleTable>::__read(&w, context.as_ptr()) }.expect("every slot");
    // SAFETY: the context is open, and the projection stays inside it.
    let own = unsafe { &raw const (*context.as_ptr()).ops };
    // SAFETY: the provider filled the table in when it opened the device.
    let own = unsafe { own.read() };
    let read = [
        table.post_send.__raw() as usize,
        table.post_recv.__raw() as usize,
        table.post_srq_recv.__raw() as usize,
        table.poll_cq.__raw() as usize,
        table.req_notify_cq.__raw() as usize,
    ];
    let held = [
        own.post_send.map(|f| f as usize),
        own.post_recv.map(|f| f as usize),
        own.post_srq_recv.map(|f| f as usize),
        own.poll_cq.map(|f| f as usize),
        own.req_notify_cq.map(|f| f as usize),
    ];
    assert_eq!(read.map(Some), held, "{}", devices[0]);
    // Five fields, five functions: a reader that answered a neighbouring field of the same
    // type would show here.
    let mut distinct = read.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), 5, "{read:x?}");
    // SAFETY: the context is open, nothing was made on it, and it is not used again.
    let closed = unsafe { verbs.always().ibv_close_device(context.as_ptr()) };
    assert_eq!(closed, 0);
    // Reading the tables told the world nothing: a slot is read, not called.
    let told: Vec<_> = watch.all().into_keys().collect();
    assert_eq!(
        told,
        [
            "ibverbs.ibv_close_device",
            "ibverbs.ibv_free_device_list",
            "ibverbs.ibv_get_device_list",
            "ibverbs.ibv_get_device_name",
            "ibverbs.ibv_open_device",
        ]
    );
    drop(first);
}

#[test]
fn every_device_answers_the_extended_query_and_advice_reaches_a_provider_that_takes_it() {
    let verbs = match Asked::resolve(&worldports_host::Host) {
        Ok(verbs) => verbs,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libibverbs.so.1 is not installed");
        }
        Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
    };
    let devices = common::devices(&verbs);
    if devices.is_empty() {
        return absent("no RDMA device is listed");
    }
    let advice = [
        0,
        libc::EINVAL,
        libc::EFAULT,
        libc::EOPNOTSUPP,
        libc::ENOMEM,
    ];
    for name in &devices {
        let context = common::open(&verbs, name).expect("the device opens");
        let mut base = abi::ibv_device_attr::default();
        // SAFETY: the context is open and `base` is valid for the write.
        let asked = unsafe { verbs.ibv_query_device(context.as_ptr(), &raw mut base) };
        assert_eq!(asked, 0, "{name}: ibv_query_device");
        // SAFETY: the context is open, and the table is used only while it is.
        let ext = unsafe { verbs.resolve_for::<Extended>(context.as_ptr()) }
            .unwrap_or_else(|e| panic!("{name}: the provider has no query_device_ex: {e}"));
        let mut attr = abi::ibv_device_attr_ex::default();
        let size = size_of::<abi::ibv_device_attr_ex>();
        // SAFETY: the context is the table's, the input is null, `attr` is valid for `size`.
        let answer = unsafe {
            ext.query_device_ex(context.as_ptr(), core::ptr::null(), &raw mut attr, size)
        };
        assert_eq!(answer, 0, "{name}: query_device_ex");
        // The first ABI's part is what ibv_query_device answered.
        assert_eq!(attr.orig_attr.phys_port_cnt, base.phys_port_cnt, "{name}");
        assert_eq!(attr.orig_attr.max_qp, base.max_qp, "{name}");
        let advised = ext.offered::<devlib_ibverbs::advise_mr>().map(|ext| {
            // SAFETY: the context is open; the domain is freed below, once.
            let pd = unsafe { verbs.ibv_alloc_pd(context.as_ptr()) };
            assert!(!pd.is_null(), "{name}: ibv_alloc_pd");
            // No range: the provider or the kernel refuses, and nothing is faulted in.
            // SAFETY: the domain is live and of the table's context; no entry is read.
            let answer = unsafe {
                ext.advise_mr(
                    pd,
                    abi::ibv_advise_mr_advice::PREFETCH,
                    0,
                    core::ptr::null_mut(),
                    0,
                )
            };
            // SAFETY: the domain is live, nothing is made on it, and it is not used again.
            assert_eq!(unsafe { verbs.always().ibv_dealloc_pd(pd) }, 0);
            answer
        });
        if let Some(answer) = advised {
            assert!(
                advice.contains(&answer),
                "{name}: advise_mr answered {answer}"
            );
        }
        println!(
            "slots: {name}: query_device_ex, {} ports, odp general caps {:#x}; advise_mr {}",
            attr.orig_attr.phys_port_cnt,
            attr.odp_caps.general_caps,
            advised.map_or_else(|| "absent".to_owned(), |a| format!("answered {a}"))
        );
        // SAFETY: the context is open, nothing made on it is left, and it is not used again.
        let closed = unsafe { verbs.always().ibv_close_device(context.as_ptr()) };
        assert_eq!(closed, 0, "{name}");
    }
}
