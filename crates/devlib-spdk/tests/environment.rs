//! The env layer on the real library, with no target and no device: it starts once, without
//! huge pages and without the PCI bus; memory is allocated, owned, registered and taken back;
//! addresses are parsed; and each answer is the one its row documents.
//!
//! The env layer starts once per process and pins the calling thread, so this file is one
//! test. Where SPDK is absent, the test says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::ffi::c_void;
use core::ptr::{NonNull, null, null_mut};

use common::{spdk, start_env};
use devlib::test_util::Watch;
use devlib_spdk::codes::{EBUSY, EINVAL};
use devlib_spdk::{Dma, DmaSpec, RegisterError, Registration, RegistrationSpec, abi};
use worldports_host::observed;

const MIB2: usize = 1 << 21;

/// How often `entry` was entered, refused, made and answered well, and made and failed.
fn counts(watch: &Watch, entry: &str) -> (u32, u32, u32, u32) {
    let seen = watch.of(entry);
    (seen.entered, seen.refused, seen.succeeded, seen.failed)
}

#[expect(
    clippy::too_many_lines,
    reason = "one process, one start of the env layer"
)]
#[test]
fn the_env_layer_starts_once_and_its_memory_is_owned_registered_and_given_back() {
    let watch = Watch::family("spdk");
    let w = observed! { observer: watch.clone() };
    let Some(s) = spdk(&w) else { return };

    // Before the start: parsing needs no env layer, and an allocation has none to ask.
    let mut addr = abi::spdk_pci_addr {
        domain: 7,
        bus: 7,
        dev: 7,
        func: 7,
    };
    assert_eq!(
        // SAFETY: `addr` is valid for the write and the text is a C string.
        unsafe { s.spdk_pci_addr_parse(&raw mut addr, c"0000:5e:00.1".as_ptr()) },
        0
    );
    assert_eq!(
        (addr.domain, addr.bus, addr.dev, addr.func),
        (0, 0x5e, 0, 1)
    );
    // SAFETY: as above.
    let bad = unsafe { s.spdk_pci_addr_parse(&raw mut addr, c"not an address".as_ptr()) };
    assert_eq!(bad, -EINVAL.get());
    assert_eq!(
        (addr.bus, addr.func),
        (0x5e, 1),
        "a failed parse leaves the address"
    );
    let mut trid = abi::spdk_nvme_transport_id::default();
    let words = c"trtype:rdma adrfam:ipv4 traddr:10.0.1.100 trsvcid:4420";
    assert_eq!(
        // SAFETY: `trid` is valid for the write and the words are a C string.
        unsafe { s.spdk_nvme_transport_id_parse(&raw mut trid, words.as_ptr()) },
        0
    );
    assert_eq!(
        (trid.trtype, trid.adrfam),
        (
            abi::spdk_nvme_transport_type::RDMA,
            abi::spdk_nvmf_adrfam::IPV4
        ),
        "values are matched without regard to case"
    );
    // SAFETY: as above.
    let bad =
        unsafe { s.spdk_nvme_transport_id_parse(&raw mut trid, c"trtype:RDMA bogus".as_ptr()) };
    assert_eq!(bad, -EINVAL.get(), "a word with no colon");
    let mut other = abi::spdk_nvme_transport_id::default();
    assert_eq!(
        // SAFETY: as above.
        unsafe { s.spdk_nvme_transport_id_parse(&raw mut other, c"trtype:NOPE".as_ptr()) },
        0
    );
    assert_eq!(
        other.trtype,
        abi::spdk_nvme_transport_type::CUSTOM,
        "an unknown transport parses"
    );
    assert!(
        // SAFETY: it reads the env layer's state.
        unsafe { s.spdk_env_dpdk_external_init() },
        "true before any start"
    );
    // SAFETY: the call is made before the env layer started, which is the failure looked for.
    assert!(unsafe { s.spdk_zmalloc(4096, 4096, null_mut(), -1, abi::SPDK_MALLOC_DMA) }.is_null());

    // A refused start starts nothing, with each kind of answer.
    let opts = abi::spdk_env_opts::sized();
    watch.refuse_next("spdk.spdk_env_init", "ENOMEM");
    // SAFETY: refused, so not made.
    assert_eq!(unsafe { s.spdk_env_init(&raw const opts) }, -12);
    watch.refuse_next("spdk.spdk_env_init", "FAILED");
    // SAFETY: refused, so not made.
    assert_eq!(unsafe { s.spdk_env_init(&raw const opts) }, -1);
    let env = start_env(&s, c"devlib-environment");
    assert_eq!(counts(&watch, "spdk.spdk_env_init"), (3, 2, 1, 0));
    assert!(
        // SAFETY: it reads the env layer's state.
        !unsafe { s.spdk_env_dpdk_external_init() },
        "SPDK started the EAL"
    );
    // A second start with options is refused by the library itself.
    let mut again = abi::spdk_env_opts::sized();
    // SAFETY: the structure is zeros with its size set.
    unsafe { s.spdk_env_opts_init(&raw mut again) };
    assert_eq!(again.opts_size, 128, "the size is kept");
    // A smaller size is kept too, and the whole structure is written all the same: a caller
    // gives it all 128 bytes, whatever size it writes.
    let mut short = abi::spdk_env_opts::sized();
    (
        short.opts_size,
        short.shm_id,
        short.mem_size,
        short.main_core,
    ) = (8, 77, 77, 77);
    // SAFETY: the structure is whole, whatever its size field says.
    unsafe { s.spdk_env_opts_init(&raw mut short) };
    assert_eq!(
        (
            short.opts_size,
            short.shm_id,
            short.mem_size,
            short.main_core
        ),
        (8, -1, -1, -1),
        "fields past the size it was given are written"
    );
    // SAFETY: the options came from `spdk_env_opts_init`; the env layer refuses them.
    assert_eq!(unsafe { s.spdk_env_init(&raw const again) }, -EINVAL.get());

    // An owned buffer: zeroed, written, and freed at its drop.
    let page = DmaSpec {
        len: 8192,
        align: 4096,
        node: None,
    };
    // SAFETY: the env layer is started here; no command exists to name the buffer.
    let mut buf = unsafe { Dma::new(&s, page) }.expect("8 KiB");
    assert_eq!((buf.len(), buf.is_empty()), (8192, false));
    assert_eq!(buf.as_mut_ptr().addr() % 4096, 0, "aligned as asked");
    assert!(buf.as_slice().iter().all(|b| *b == 0), "zeroed");
    buf.as_mut_slice()[8191] = 0x5a;
    assert_eq!(buf.as_slice()[8191], 0x5a);
    drop(buf);
    assert_eq!(counts(&watch, "spdk.spdk_free"), (1, 0, 1, 0));
    // What cannot be allocated comes back as its spec, with no reason; so does a refusal.
    for (spec, why) in [
        (
            DmaSpec {
                len: 4096,
                align: 100,
                node: None,
            },
            "an alignment past a cache line that is no power of two",
        ),
        (
            DmaSpec {
                len: 1 << 40,
                align: 4096,
                node: None,
            },
            "more than the env layer has",
        ),
    ] {
        // SAFETY: as above.
        let failed = unsafe { Dma::new(&s, spec) }.expect_err(why);
        assert_eq!(failed.to_string(), "spdk.spdk_zmalloc failed");
        assert_eq!(failed.error().kind(), std::io::ErrorKind::Other);
        assert_eq!(failed.into_spec(), spec);
    }
    let before = counts(&watch, "spdk.spdk_zmalloc");
    // SAFETY: as above; an empty buffer is refused before the library is asked.
    let empty = unsafe { Dma::new(&s, DmaSpec { len: 0, ..page }) }.expect_err("no bytes");
    assert_eq!(empty.error().raw_os_error(), Some(EINVAL.get()));
    assert_eq!(
        counts(&watch, "spdk.spdk_zmalloc"),
        before,
        "no call was made"
    );
    watch.refuse_next("spdk.spdk_zmalloc", "FAILED");
    // SAFETY: refused, so not made.
    let (spec, source) = unsafe { Dma::new(&s, page) }
        .expect_err("refused")
        .into_parts();
    assert_eq!((spec, source.kind()), (page, std::io::ErrorKind::Other));
    // A buffer given up is the program's to free; a null pointer is freed too.
    // SAFETY: as above.
    let (raw, len) = unsafe { Dma::new(&s, page) }.expect("8 KiB").into_raw();
    assert_eq!(len, 8192);
    assert_eq!(
        counts(&watch, "spdk.spdk_free"),
        (1, 0, 1, 0),
        "into_raw frees nothing"
    );
    // SAFETY: the buffer came from the env layer and is not used again.
    unsafe { s.spdk_free(raw) };
    // SAFETY: null is allowed.
    unsafe { s.spdk_free(null_mut()) };
    // The library's own refusals of an allocation, on the raw entry.
    let mut unused = 0_u64;
    // SAFETY: a call the library refuses: no flag.
    let no_flag = unsafe { s.spdk_zmalloc(4096, 4096, null_mut(), -1, 0) };
    // SAFETY: a call the library refuses: a non-null `unused`, which it does not write.
    let with_unused =
        unsafe { s.spdk_zmalloc(4096, 4096, &raw mut unused, -1, abi::SPDK_MALLOC_DMA) };
    assert!(no_flag.is_null() && with_unused.is_null());
    // Another flag alone is no refusal: the memory is the env layer's, and not a device's.
    // SAFETY: the env layer is started, and the memory is freed below.
    let shared = unsafe { s.spdk_zmalloc(4096, 64, null_mut(), -1, abi::SPDK_MALLOC_SHARE) };
    assert!(!shared.is_null(), "a flag other than SPDK_MALLOC_DMA");
    // SAFETY: the memory came from the env layer and is not used again.
    unsafe { s.spdk_free(shared) };

    // With no PCI bus the env layer translates nothing.
    let mut size = 4096_u64;
    // SAFETY: as above.
    let own = unsafe { Dma::new(&s, page) }.expect("8 KiB");
    // SAFETY: the buffer is live and `size` is valid for the read and the write.
    let phys = unsafe { s.spdk_vtophys(own.as_slice().as_ptr().cast(), &raw mut size) };
    assert_eq!(phys, abi::SPDK_VTOPHYS_ERROR);
    watch.refuse_next("spdk.spdk_vtophys", "FAILED");
    // SAFETY: refused, so not made.
    assert_eq!(unsafe { s.spdk_vtophys(null(), null_mut()) }, u64::MAX);
    drop(own);

    // Memory the program got elsewhere: 2 MiB of it.
    // SAFETY: an anonymous private mapping of 4 MiB, which touches nothing that exists.
    let map = unsafe {
        libc::mmap(
            null_mut(),
            2 * MIB2,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    assert_ne!(map, libc::MAP_FAILED);
    let range: *mut c_void = map.map_addr(|at| at.next_multiple_of(MIB2));
    // SAFETY: the range is mapped and stays so until it is unregistered, below.
    assert_eq!(unsafe { s.spdk_mem_register(range, MIB2) }, 0);
    // SAFETY: as above; the library refuses a range it already has.
    assert_eq!(unsafe { s.spdk_mem_register(range, MIB2) }, -EBUSY.get());
    // SAFETY: a length that is not a whole number of 4 KiB pages is refused, and read no
    // further.
    assert_eq!(unsafe { s.spdk_mem_register(range, 4097) }, -EINVAL.get());
    watch.refuse_next("spdk.spdk_mem_register", "ENOMEM");
    // SAFETY: refused, so not made.
    assert_eq!(unsafe { s.spdk_mem_register(range, MIB2) }, -12);
    // SAFETY: no command names the range.
    assert_eq!(unsafe { s.spdk_mem_unregister(range, MIB2) }, 0);
    // SAFETY: the range is no longer registered, which the library says.
    assert_eq!(unsafe { s.spdk_mem_unregister(range, MIB2) }, -EINVAL.get());

    // The owner: whole 2 MiB pages only, refused typed before any call; a count of the env.
    let at = NonNull::new(range.cast::<u8>()).expect("mapped");
    let off_grid = [
        RegistrationSpec {
            at: at.map_addr(|a| a.saturating_add(4096)),
            len: MIB2,
        },
        RegistrationSpec { at, len: 4096 },
        RegistrationSpec { at, len: 0 },
    ];
    for spec in off_grid {
        // SAFETY: refused before any call.
        let refused = unsafe { Registration::new(&s, &env, spec) }.expect_err("off the grid");
        assert!(
            matches!(refused, RegisterError::Unaligned { .. }),
            "{refused}"
        );
        let (back, why) = refused.into_parts();
        assert_eq!((back.len, why.raw_os_error()), (spec.len, Some(22)));
    }
    let spec = RegistrationSpec { at, len: MIB2 };
    // SAFETY: the range is mapped and stays so until the registration is ended, below.
    let made = unsafe { Registration::new(&s, &env, spec) };
    // Plain pages the layer gives no device address (with no PCI device the IOMMU maps
    // nothing, and a process without `CAP_SYS_ADMIN` reads no physical address): the library
    // takes the range anyway, and the owner refuses it typed, unregistered again.
    let mut not_huge = false;
    let registered = match made {
        Err(RegisterError::Untranslated { page, .. }) => {
            assert_eq!(page, at.addr().get());
            assert_eq!(env.counts(), 1);
            println!("environment: plain pages, untranslated, refused typed");
            None
        }
        // Where no IOMMU maps for the devices, plain pages are refused before any call.
        Err(RegisterError::NotHugePage { page, .. }) => {
            assert_eq!(page, at.addr().get());
            assert_eq!(env.counts(), 1);
            println!("environment: plain pages with no IOMMU, refused typed");
            not_huge = true;
            None
        }
        made => Some(made.expect("registered")),
    };
    let untranslated = registered.is_none();
    if let Some(registered) = registered {
        assert_eq!((registered.len(), env.counts()), (MIB2, 2));
        // SAFETY: as above.
        let again = unsafe { Registration::new(&s, &env, spec) }.expect_err("one registration");
        match again {
            RegisterError::Refused(e) => assert_eq!(e.error().raw_os_error(), Some(EBUSY.get())),
            other => panic!("the library's refusal: {other}"),
        }
        let kept = registered.clone();
        let registered = registered
            .unregister()
            .expect_err("a clone holds a count")
            .into_owner();
        drop(kept);
        registered.unregister().expect("the last count unregisters");
        assert_eq!(env.counts(), 1);
    }
    // SAFETY: the mapping is this test's own, and nothing refers to it.
    assert_eq!(unsafe { libc::munmap(map, 2 * MIB2) }, 0);
    // Refused before any call where no IOMMU maps (not this rig's case): the counts differ
    // by the plain-page registration that was never made.
    if !not_huge {
        let typed = if untranslated {
            (5, 1, 2, 2)
        } else {
            (6, 1, 2, 3)
        };
        assert_eq!(counts(&watch, "spdk.spdk_mem_register"), typed);
        assert_eq!(counts(&watch, "spdk.spdk_mem_unregister"), (3, 0, 2, 1));
    }

    env.fini().expect("nothing holds the env layer");
    assert_eq!(counts(&watch, "spdk.spdk_env_fini"), (1, 0, 1, 0));
    assert_eq!(
        watch.refused(),
        5,
        "two starts, an allocation, a translation, a registration"
    );
}
