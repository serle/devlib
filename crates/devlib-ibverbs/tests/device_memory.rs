//! Memory on the device itself, on every device the host lists: a ConnectX allocates it,
//! copies whole words both ways, and refuses its limit; a range off the 4-byte grid or past
//! the end is refused in both directions before the provider is called. A device without
//! device memory (irdma: `max_dm_size` 0) answers `EOPNOTSUPP`.
//!
//! Where the library or a device is absent, the test says so and passes.

use devlib::LoadError;
use devlib::test_util::{Watch, absent};
use devlib_ibverbs::{
    CopyError, Device, Dm, DmMr, DmMrSpec, Facts, LinkLayer, Pd, PortFacts, Provider, abi, free_dm,
    ibv_dereg_mr, memcpy_from_dm, memcpy_to_dm, reg_dm_mr,
};
use worldports::Call;
use worldports_host::observed;

/// What a device takes.
#[devlib::table(library = devlib_ibverbs::Ibverbs)]
struct Verbs {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
    ibv_alloc_pd: _,
    ibv_dealloc_pd: _,
    ibv_dereg_mr: _,
}

/// Device memory's allocation, read from the open device.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
struct Alloc {
    alloc_dm: _,
    free_dm: _,
    query_device_ex: _,
    reg_dm_mr: _,
    query_port: _,
    ibv_query_port: _,
}

/// Its copies, read from the allocation.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_dm))]
struct Copies {
    memcpy_to_dm: _,
    memcpy_from_dm: _,
}

#[test]
fn device_memory_copies_whole_words_inside_the_allocation_both_ways() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let verbs = match Verbs::resolve(&w) {
        Ok(verbs) => verbs,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libibverbs.so.1 is not installed");
        }
        Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
    };
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/infiniband")
        .map(|dir| {
            dir.filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    if names.is_empty() {
        return absent("this host lists no RDMA device");
    }
    let mut copied = 0;
    for name in &names {
        let device = Device::open(&verbs, name).expect("a listed device opens");
        // SAFETY: the context is open: `device` holds it.
        let ops = match unsafe { verbs.resolve_for::<Alloc>(device.context().as_ptr()) } {
            Ok(ops) => ops,
            Err(LoadError::NotOffered { .. }) => {
                eprintln!("{name}: no device memory (the provider leaves the slot empty)");
                continue;
            }
            Err(other) => panic!("{name}: {other}"),
        };
        let mut attr = abi::ibv_device_attr_ex::default();
        let size = size_of::<abi::ibv_device_attr_ex>();
        // SAFETY: the context is the table's, the input is null, `attr` is valid for `size`.
        let answer = unsafe {
            ops.query_device_ex(
                device.context().as_ptr(),
                core::ptr::null(),
                &raw mut attr,
                size,
            )
        };
        assert_eq!(answer, 0, "{name}: query_device_ex");
        let most = usize::try_from(attr.max_dm_size).expect("a size");
        if most == 0 {
            // SAFETY: `ops` was read for the device's context.
            let none = unsafe { Dm::new(&ops, &device, 64) }.expect_err("no device memory");
            assert_eq!(
                none.error().raw_os_error(),
                Some(libc::EOPNOTSUPP),
                "{name}"
            );
            eprintln!("{name}: max_dm_size 0, and an allocation answers EOPNOTSUPP");
            continue;
        }
        // SAFETY: (each allocation) `ops` was read for the device's context.
        let past = unsafe { Dm::new(&ops, &device, most + 4) }.expect_err("past the limit");
        let code = past.error().raw_os_error();
        assert!(
            matches!(code, Some(libc::ENOMEM | libc::EINVAL)),
            "{name}: {past:?}"
        );
        // SAFETY: as above.
        let whole = unsafe { Dm::new(&ops, &device, most) }.expect("the most there is");
        whole.free().expect("freed");

        // SAFETY: as above.
        let dm = unsafe { Dm::new(&ops, &device, 4096) }.expect("4 KiB of device memory");
        assert_eq!((dm.len(), device.counts()), (4096, 2));
        // SAFETY: the allocation is live: `dm` holds it.
        let copies = unsafe { verbs.resolve_for::<Copies>(dm.as_ptr()) }.expect("its copies");

        let words: Vec<u8> = (0..64_u8).map(|b| b.wrapping_mul(37)).collect();
        // SAFETY: (each copy) `copies` was read for `dm`.
        unsafe { dm.copy_in(&copies, 128, &words) }.expect("whole words in");
        let mut back = vec![0_u8; 64];
        // SAFETY: as above.
        unsafe { dm.copy_out(&copies, 128, &mut back) }.expect("whole words out");
        assert_eq!(back, words, "{name}: the bytes come back");

        // Off the grid or past the end: refused in both directions before the provider.
        let entered = (
            watch.of(memcpy_to_dm::ENTRY).entered,
            watch.of(memcpy_from_dm::ENTRY).entered,
        );
        let mut buf = [0_u8; 8];
        for (offset, len) in [(2, 8), (0, 6), (1, 3)] {
            // SAFETY: as above.
            let into = unsafe { dm.copy_in(&copies, offset, &words[..len]) };
            assert!(matches!(into, Err(CopyError::Unaligned { .. })), "{into:?}");
            // SAFETY: as above.
            let out = unsafe { dm.copy_out(&copies, offset, &mut buf[..len]) };
            assert!(matches!(out, Err(CopyError::Unaligned { .. })), "{out:?}");
        }
        // SAFETY: as above.
        let into = unsafe { dm.copy_in(&copies, 4092, &words[..8]) };
        assert!(
            matches!(into, Err(CopyError::OutOfRange { .. })),
            "{into:?}"
        );
        // SAFETY: as above.
        let out = unsafe { dm.copy_out(&copies, usize::MAX - 3, &mut buf[..4]) };
        assert!(matches!(out, Err(CopyError::OutOfRange { .. })), "{out:?}");
        assert_eq!(
            (
                watch.of(memcpy_to_dm::ENTRY).entered,
                watch.of(memcpy_from_dm::ENTRY).entered,
            ),
            entered,
            "no refused copy reached the provider"
        );

        // A registration over it, addressed from 0: it holds a count of the memory, and is
        // refused windows (`MW_BIND` is EINVAL on mlx5), an empty range and one past the end
        // before the provider is called.
        let pd = Pd::new(&verbs, &device).expect("a domain");
        let access = abi::ibv_access_flags::LOCAL_WRITE
            .union(abi::ibv_access_flags::REMOTE_READ)
            .union(abi::ibv_access_flags::REMOTE_WRITE);
        let spec = DmMrSpec {
            pd: &pd,
            dm: &dm,
            offset: 1024,
            len: 2048,
            access,
        };
        let tried = watch.of(reg_dm_mr::ENTRY).entered;
        for refused in [
            DmMrSpec {
                access: access.union(abi::ibv_access_flags::MW_BIND),
                ..spec
            },
            DmMrSpec { len: 0, ..spec },
            DmMrSpec { len: 3073, ..spec },
            DmMrSpec {
                offset: u64::MAX,
                ..spec
            },
        ] {
            // SAFETY: (each registration) `ops` was read for the memory's device's context.
            let error = unsafe { DmMr::register(&ops, &verbs, refused) }.expect_err("refused");
            assert_eq!(error.error().raw_os_error(), Some(libc::EINVAL), "{name}");
        }
        assert_eq!(
            watch.of(reg_dm_mr::ENTRY).entered,
            tried,
            "none reached the provider"
        );
        // SAFETY: as above.
        let region = unsafe { DmMr::register(&ops, &verbs, spec) }.expect("registered");
        assert_eq!((region.iova(), region.len(), dm.counts()), (0, 2048, 2));
        assert!(region.rkey() != 0 || region.lkey() != 0, "{name}: keys");
        // The memory's own handle goes first: the registration keeps it allocated.
        let (freed, deregistered) = (
            watch.of(free_dm::ENTRY).succeeded,
            watch.of(ibv_dereg_mr::ENTRY).succeeded,
        );
        let held = dm.clone();
        drop(region);
        assert_eq!(
            watch.of(ibv_dereg_mr::ENTRY).succeeded,
            deregistered + 1,
            "{name}"
        );
        assert_eq!(
            (held.counts(), watch.of(free_dm::ENTRY).succeeded),
            (2, freed)
        );
        drop(held);
        drop(pd);

        // Counted: a clone keeps it; the last count frees it, and the device's count goes.
        let kept = dm.clone();
        let dm = dm.free().expect_err("a clone holds a count").into_owner();
        drop(kept);
        drop(copies);
        dm.free().expect("the last count frees it");
        assert_eq!(device.counts(), 1);
        eprintln!("{name}: 4 KiB allocated, 64 bytes copied both ways; max_dm_size {most}");
        copied += 1;
    }
    eprintln!("device memory on {copied} of {} devices", names.len());
}

/// Each device's facts: windows from `max_mw` (the E810 sets the bit with none), device
/// memory on the ConnectX alone, and on-demand paging as each provider says.
#[test]
fn each_device_says_what_it_can_do_and_windows_come_from_max_mw() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Ok(verbs) = Verbs::resolve(&w) else {
        return absent("libibverbs.so.1 is not installed");
    };
    let Ok(dir) = std::fs::read_dir("/sys/class/infiniband") else {
        return absent("this host lists no RDMA device");
    };
    let mut names: Vec<String> = dir
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for name in &names {
        let device = Device::open(&verbs, name).expect("a listed device opens");
        // SAFETY: the context is open: `device` holds it.
        let ops = unsafe { verbs.resolve_for::<Alloc>(device.context().as_ptr()) }
            .expect("a current provider");
        // SAFETY: `ops` was read for the device's context.
        let facts = unsafe { Facts::of(&ops, &device) }.expect("the device's facts");
        // SAFETY: as above.
        let port = unsafe { PortFacts::of(&ops, &device, 1) }.expect("port 1");
        eprintln!("{name}: {facts:?}; port 1 {port:?}");
        assert_eq!(port.link, LinkLayer::Ethernet, "{name}: RoCE or iWARP");
        assert!(
            port.max_mtu >= 1024 && port.max_message > 0,
            "{name}: {port:?}"
        );
        if port.active {
            assert!(
                port.mtu >= 256 && port.mtu <= port.max_mtu,
                "{name}: {port:?}"
            );
        }
        let driver = std::fs::read_link(format!("/sys/class/infiniband/{name}/device/driver"))
            .map(|link| link.to_string_lossy().into_owned())
            .unwrap_or_default();
        if driver.ends_with("mlx5_core") {
            assert_eq!(facts.provider, Provider::Mlx5, "{name}");
            assert!(
                facts.windows() && facts.max_dm_size > 0,
                "{name}: {facts:?}"
            );
            assert!(facts.odp, "{name}: mlx5 pages on demand");
        } else if driver.ends_with("ice") {
            assert_eq!(facts.provider, Provider::Irdma, "{name}");
            assert!(!facts.windows(), "{name}: max_mw 0, whatever the bit");
            assert_eq!(facts.max_dm_size, 0, "{name}");
            assert!(!facts.odp, "{name}: irdma has no on-demand paging");
        }
    }
}
