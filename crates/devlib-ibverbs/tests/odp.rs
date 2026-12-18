//! On-demand paging (IB5), on every device the host lists: where the device pages on demand
//! (the ConnectX), an `ON_DEMAND` registration over anonymous pages is advised (prefetch for
//! writing, flushed) inside its range, refused `EINVAL` outside it before the provider is
//! called, and answered `EFAULT` for pages unmapped since (P38). An implicit registration
//! (the whole address space) is refused before any call. Where the device has no on-demand
//! paging (irdma), the registration is the provider's to refuse, and is said.
//!
//! Where the library or a device is absent, the test says so and passes.

mod common;

use core::ptr::NonNull;

use devlib::LoadError;
use devlib::test_util::{Watch, absent};
use devlib_ibverbs::{Device, Facts, Mr, MrSpec, Pd, Range, abi, advise_mr};
use worldports::Call;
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
    ibv_reg_mr: _,
    ibv_reg_mr_iova2: Option<_>,
    ibv_reg_dmabuf_mr: Option<_>,
    ibv_dereg_mr: _,
}

/// The context's slots this test asks.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
struct Odp {
    query_device_ex: _,
    advise_mr: _,
}

const LEN: usize = 4 << 20;
const FLUSH: u32 = 1;

#[test]
fn an_on_demand_registration_is_advised_inside_its_range_only() {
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
        return absent("this host lists no RDMA device");
    }
    let access = abi::ibv_access_flags::LOCAL_WRITE
        .union(abi::ibv_access_flags::REMOTE_WRITE)
        .union(abi::ibv_access_flags::ON_DEMAND);
    let mut advised = 0;
    for name in &names {
        let device = Device::open(&verbs, name).expect("a listed device opens");
        // SAFETY: the context is open: `device` holds it.
        let ops = match unsafe { verbs.resolve_for::<Odp>(device.context().as_ptr()) } {
            Ok(ops) => ops,
            Err(LoadError::NotOffered { .. }) => {
                println!("odp: {name}: the provider has no advise_mr");
                continue;
            }
            Err(other) => panic!("{name}: {other}"),
        };
        let mut attr = abi::ibv_device_attr_ex::default();
        // SAFETY: the context is the table's; the input is null; `attr` is valid for its size.
        let answer = unsafe {
            ops.query_device_ex(
                device.context().as_ptr(),
                core::ptr::null(),
                &raw mut attr,
                size_of::<abi::ibv_device_attr_ex>(),
            )
        };
        assert_eq!(answer, 0, "{name}");
        let facts = Facts::from_attr(&attr);
        let pd = Pd::new(&verbs, &device).expect("a domain");

        // The implicit form: refused before the provider.
        let registered = watch.of("ibverbs.ibv_reg_mr").entered;
        let implicit = MrSpec {
            pd: &pd,
            range: Range::Host {
                addr: NonNull::<u8>::dangling(),
                len: usize::MAX,
            },
            access,
            iova: None,
        };
        // SAFETY: refused before any call; nothing is registered.
        let refused = unsafe { Mr::<_>::register(&verbs, implicit) }.expect_err("implicit");
        assert_eq!(refused.error().raw_os_error(), Some(libc::EINVAL));
        assert_eq!(
            watch.of("ibverbs.ibv_reg_mr").entered,
            registered,
            "no call"
        );

        // SAFETY: a fresh private anonymous mapping, unmapped below.
        let at = unsafe {
            libc::mmap(
                core::ptr::null_mut(),
                LEN,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        assert_ne!(at, libc::MAP_FAILED);
        let addr = NonNull::new(at.cast::<u8>()).expect("mapped");
        let spec = MrSpec {
            pd: &pd,
            range: Range::Host { addr, len: LEN },
            access,
            iova: None,
        };
        // SAFETY: the pages stay mapped until the registration is gone, but for the half this
        // test unmaps on purpose, which an on-demand registration tolerates (it faults, P38).
        let mr = match unsafe { Mr::<_>::register(&verbs, spec) } {
            Ok(mr) => mr,
            Err(e) => {
                assert!(!facts.odp, "{name}: pages on demand, and refused: {e:?}");
                println!(
                    "odp: {name}: no on-demand paging, registration answers {:?}",
                    e.error().kind()
                );
                // SAFETY: the mapping is this test's; nothing registers it.
                unsafe { libc::munmap(at, LEN) };
                continue;
            }
        };
        assert!(
            facts.odp,
            "{name}: an on-demand registration where the device says none"
        );
        let half = (LEN / 2) as u64;
        // SAFETY: (each advice) `ops` was read for this registration's context.
        unsafe {
            mr.advise(
                &ops,
                abi::ibv_advise_mr_advice::PREFETCH_WRITE,
                FLUSH,
                &[(0, half), (half, half)],
            )
        }
        .expect("prefetched, both halves");

        let entered = watch.of(advise_mr::ENTRY).entered;
        for outside in [&[][..], &[(0, 0)], &[(half, half + 1)], &[(u64::MAX, 2)]] {
            // SAFETY: as above.
            let refused =
                unsafe { mr.advise(&ops, abi::ibv_advise_mr_advice::PREFETCH, FLUSH, outside) };
            assert_eq!(
                refused.map_err(|e| e.raw_os_error()),
                Err(Some(libc::EINVAL)),
                "{outside:?}"
            );
        }
        assert_eq!(
            watch.of(advise_mr::ENTRY).entered,
            entered,
            "no call for a range outside"
        );

        // P38: pages unmapped since the registration fault, and the flushed prefetch says so.
        // SAFETY: the second half is this test's; the registration tolerates its absence.
        unsafe { libc::munmap(at.cast::<u8>().wrapping_add(LEN / 2).cast(), LEN / 2) };
        // SAFETY: as above.
        let gone = unsafe {
            mr.advise(
                &ops,
                abi::ibv_advise_mr_advice::PREFETCH_WRITE,
                FLUSH,
                &[(half, half)],
            )
        };
        assert_eq!(
            gone.map_err(|e| e.raw_os_error()),
            Err(Some(libc::EFAULT)),
            "{name}: P38"
        );
        mr.deregister().expect("deregistered");
        // SAFETY: the first half is still mapped, and nothing registers it now.
        unsafe { libc::munmap(at, LEN / 2) };
        advised += 1;
        println!(
            "odp: {name}: prefetched 4 MiB on demand; outside refused first; unmapped pages EFAULT"
        );
    }
    if advised == 0 {
        println!("odp: no device here pages on demand");
    }
}
