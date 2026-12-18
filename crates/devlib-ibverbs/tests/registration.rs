//! A memory registration on the real library, from listing the devices to closing the one it
//! opened, in a world whose observer is told every call: each is counted and labelled, each
//! one that can be refused is refused in turn, and after every run what was created was
//! destroyed.
//!
//! It opens a device and pins one page; it sends nothing and changes nothing on a card. Where
//! the library or a device is absent, each test says so and passes.

use core::ffi::{CStr, c_int, c_void};
use std::io;

use devlib::LoadError;
use devlib::test_util::{Seen, Watch, absent};
use devlib_ibverbs::{
    Ibverbs, abi, ibv_alloc_pd, ibv_close_device, ibv_dealloc_pd, ibv_dereg_mr,
    ibv_free_device_list, ibv_get_device_list, ibv_open_device, ibv_query_device, ibv_reg_mr,
    ibv_reg_mr_iova2,
};
use worldports::{Call, LibraryCall, World};
use worldports_host::observed;

/// The entries a registration needs.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:verbs" = devlib::Version::node("IBVERBS_1.1")))]
struct Registration {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
    ibv_query_device: _,
    ibv_alloc_pd: _,
    ibv_dealloc_pd: _,
    ibv_reg_mr: _,
    ibv_dereg_mr: _,
    /// Newer than the library's first node: absent from an old one.
    ibv_reg_mr_iova2: Option<_>,
}

worldports::sites! {
    registration.pin: call(devlib_ibverbs::ibv_reg_mr),
    registration.unpin: call(devlib_ibverbs::ibv_dereg_mr),
}

type Bound<W> = devlib_ibverbs::Bound<W, &'static Registration>;

/// Everything created was destroyed: each creating entry succeeded as often as its destroying
/// entry ran.
fn assert_nothing_leaks(watch: &Watch) {
    for (made, unmade) in [
        (ibv_get_device_list::ENTRY, ibv_free_device_list::ENTRY),
        (ibv_open_device::ENTRY, ibv_close_device::ENTRY),
        (ibv_alloc_pd::ENTRY, ibv_dealloc_pd::ENTRY),
        (ibv_reg_mr::ENTRY, ibv_dereg_mr::ENTRY),
    ] {
        assert_eq!(
            watch.of(made).succeeded,
            watch.of(unmade).succeeded,
            "{made} against {unmade}"
        );
        assert_eq!(watch.of(unmade).failed, 0, "{unmade} failed");
    }
}

/// Where a walk stopped, and the answer it stopped at.
#[derive(Debug, PartialEq, Eq)]
enum Stopped {
    /// No device is listed.
    NoDevice,
    /// The entry failed with this `errno`.
    Errno(&'static str, Option<i32>),
    /// The entry returned this code.
    Code(&'static str, c_int),
}

fn errno() -> Option<i32> {
    io::Error::last_os_error().raw_os_error()
}

/// What a completed walk learned.
#[derive(Debug)]
struct Walked {
    devices: c_int,
    name: String,
    ports: u8,
    lkey: u32,
}

/// Lists the devices, opens the first, queries it, registers one page in a fresh domain, and
/// undoes all of it. Whatever stops it, everything made up to there is unmade first.
fn walk<W: World>(verbs: &Bound<W>) -> Result<Walked, Stopped> {
    let mut devices: c_int = 77;
    // SAFETY: `devices` is valid for the write; the list is freed once, below.
    let list = unsafe { verbs.ibv_get_device_list(&raw mut devices) };
    if list.is_null() {
        let stopped = Stopped::Errno(ibv_get_device_list::ENTRY, errno());
        assert_eq!(devices, 0, "a failed listing stores no devices");
        return Err(stopped);
    }
    // SAFETY: the list is null-terminated, so its first element is readable.
    let device = unsafe { list.read() };
    let opened = if device.is_null() || std::env::var_os("DEVLIB_NO_DEVICES").is_some() {
        Err(Stopped::NoDevice)
    } else {
        // SAFETY: the device is of the list, which is not yet freed.
        let name = unsafe { verbs.ibv_get_device_name(device) };
        // SAFETY: the library answers a C string the device owns, and the list is not freed.
        let name = unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned();
        // SAFETY: as above; the context is closed once, in `on_context`'s caller below.
        let context = unsafe { verbs.ibv_open_device(device) };
        if context.is_null() {
            Err(Stopped::Errno(ibv_open_device::ENTRY, errno()))
        } else {
            Ok((name, context))
        }
    };
    // SAFETY: the list came from the call above; no device of it is used after this.
    unsafe { verbs.always().ibv_free_device_list(list) };
    let (name, context) = opened?;
    let walked = on_context(verbs, context);
    // SAFETY: the context is open, everything made on it is gone, and it is not used again.
    let closed = unsafe { verbs.always().ibv_close_device(context) };
    assert_eq!(closed, 0, "ibv_close_device");
    let (ports, lkey) = walked?;
    Ok(Walked {
        devices,
        name,
        ports,
        lkey,
    })
}

/// The part of the walk on an open device: its port count, and the key of one registered page.
fn on_context<W: World>(
    verbs: &Bound<W>,
    context: *mut abi::ibv_context,
) -> Result<(u8, u32), Stopped> {
    let mut attr = abi::ibv_device_attr::default();
    // SAFETY: the context is open and `attr` is valid for the write.
    let code = unsafe { verbs.ibv_query_device(context, &raw mut attr) };
    if code != 0 {
        return Err(Stopped::Code(ibv_query_device::ENTRY, code));
    }
    // SAFETY: the context is open; the domain is freed once, below.
    let pd = unsafe { verbs.ibv_alloc_pd(context) };
    if pd.is_null() {
        return Err(Stopped::Errno(ibv_alloc_pd::ENTRY, errno()));
    }
    let mut page = vec![0_u8; 4096].into_boxed_slice();
    let access = abi::ibv_access_flags::LOCAL_WRITE.bits().cast_signed();
    // SAFETY: the domain is live, and `page` outlives the region, which is deregistered below.
    let mr = unsafe {
        verbs
            .at(sites::PIN)
            .ibv_reg_mr(pd, page.as_mut_ptr().cast::<c_void>(), page.len(), access)
    };
    let registered = if mr.is_null() {
        Err(Stopped::Errno(ibv_reg_mr::ENTRY, errno()))
    } else {
        // SAFETY: the library answered a live region.
        let region = unsafe { mr.read() };
        assert_eq!(region.length, page.len());
        let lkey = region.lkey;
        // SAFETY: the region is live, nothing names it, and it is not used again.
        let code = unsafe { verbs.at(sites::UNPIN).always().ibv_dereg_mr(mr) };
        assert_eq!(code, 0, "ibv_dereg_mr");
        Ok(lkey)
    };
    // SAFETY: the domain is live, its one region is gone, and it is not used again.
    let code = unsafe { verbs.always().ibv_dealloc_pd(pd) };
    assert_eq!(code, 0, "ibv_dealloc_pd");
    drop(page);
    Ok((attr.phys_port_cnt, registered?))
}

/// The entries that say who a device is.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:identity" = devlib::Version::node("IBVERBS_1.1")))]
struct Identity {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_get_device_guid: _,
    ibv_open_device: _,
    ibv_close_device: _,
    ibv_query_gid: _,
}

/// The 16-bit groups of hexadecimal the kernel prints an identifier or an address as, as
/// bytes in the order of the wire.
fn kernel_bytes(path: &str) -> Vec<u8> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    text.trim()
        .split(':')
        .flat_map(|group| {
            let group = u16::from_str_radix(group, 16).unwrap_or_else(|e| panic!("{text}: {e}"));
            group.to_be_bytes()
        })
        .collect()
}

#[test]
fn a_device_says_its_identifier_and_its_first_address_as_the_kernel_does() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let verbs = match Identity::resolve(&w) {
        Ok(verbs) => verbs,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libibverbs.so.1 is not installed");
        }
        Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
    };
    // SAFETY: a null count is allowed; the list is freed once, below.
    let list = unsafe { verbs.ibv_get_device_list(core::ptr::null_mut()) };
    assert!(!list.is_null(), "ibv_get_device_list: {:?}", errno());
    // SAFETY: the list is null-terminated, so its first element is readable.
    let device = unsafe { list.read() };
    if device.is_null() || std::env::var_os("DEVLIB_NO_DEVICES").is_some() {
        // SAFETY: the list came from the call above, and is not used again.
        unsafe { verbs.always().ibv_free_device_list(list) };
        return absent("no RDMA device is listed");
    }
    // SAFETY: the device is of the list, which is not yet freed.
    let name = unsafe { verbs.ibv_get_device_name(device) };
    // SAFETY: the library answers a C string the device owns, and the list is not freed.
    let name = unsafe { CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: the device is of the list, which is not yet freed.
    let guid = unsafe { verbs.ibv_get_device_guid(device) };
    // SAFETY: as above; the context is closed once, below.
    let context = unsafe { verbs.ibv_open_device(device) };
    // SAFETY: the list came from the call above; no device of it is used after this.
    unsafe { verbs.always().ibv_free_device_list(list) };
    assert!(!context.is_null(), "ibv_open_device: {:?}", errno());
    let mut gid = abi::ibv_gid { raw: [0x77; 16] };
    // SAFETY: the context is open, `gid` is valid for the write, and ports count from 1.
    let asked = unsafe { verbs.ibv_query_gid(context, 1, 0, &raw mut gid) };
    // An index past any table is the function's one failure: -1, no reason promised, and
    // the caller's memory left alone.
    let mut past = abi::ibv_gid { raw: [0x77; 16] };
    // SAFETY: as above.
    let refused = unsafe { verbs.ibv_query_gid(context, 1, 100_000, &raw mut past) };
    // SAFETY: every bit pattern is a value of the 16 bytes.
    assert_eq!((refused, unsafe { past.raw }), (-1, [0x77; 16]));
    // SAFETY: the context is open, nothing was made on it, and it is not used again.
    let closed = unsafe { verbs.always().ibv_close_device(context) };
    assert_eq!((asked, closed), (0, 0));

    // The identifier is in the order of the wire whatever the host's, so its bytes as they
    // lie in memory are the kernel's.
    let sys = format!("/sys/class/infiniband/{name}");
    assert_eq!(
        guid.to_ne_bytes().as_slice(),
        kernel_bytes(&format!("{sys}/node_guid")),
        "{name}"
    );
    // SAFETY: every bit pattern is a value of the 16 bytes.
    let address = unsafe { gid.raw };
    assert_eq!(
        address.as_slice(),
        kernel_bytes(&format!("{sys}/ports/1/gids/0")),
        "{name}"
    );
    assert_eq!(watch.of("ibverbs.ibv_get_device_guid"), Seen::ONCE);
    // The world was told the failure with no code: the row's one failure, `FAILED`.
    let queries = watch.of("ibverbs.ibv_query_gid");
    assert_eq!(
        (queries.entered, queries.succeeded, queries.failed),
        (2, 1, 1)
    );
    assert_eq!(
        <devlib_ibverbs::ibv_query_gid as LibraryCall>::CODES,
        [("FAILED", worldports::NO_CODE)]
    );
}

/// The table in `w`; `None`, said once, where this machine has no libibverbs.
fn verbs<W: World>(w: &W) -> Option<Bound<W>> {
    match Registration::resolve(w) {
        Ok(verbs) => Some(verbs),
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            absent("libibverbs.so.1 is not installed");
            None
        }
        Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
    }
}

#[test]
fn a_registration_is_told_call_by_call_and_leaves_nothing() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(verbs) = verbs(&w) else { return };
    let walked = match walk(&verbs) {
        Ok(walked) => walked,
        Err(Stopped::NoDevice) => return absent("no RDMA device is listed"),
        Err(other) => panic!("the walk stopped: {other:?}"),
    };
    assert!(
        walked.devices >= 1 && !walked.name.is_empty() && walked.ports >= 1,
        "{walked:?}"
    );
    assert_ne!(walked.lkey, 0, "{walked:?}");
    for entry in Ibverbs::ENTRIES {
        let listed = [
            "ibv_get_device_list",
            "ibv_free_device_list",
            "ibv_get_device_name",
            "ibv_open_device",
            "ibv_close_device",
            "ibv_query_device",
            "ibv_alloc_pd",
            "ibv_dealloc_pd",
            "ibv_reg_mr",
            "ibv_dereg_mr",
        ];
        let seen = watch.of(&format!("ibverbs.{entry}"));
        if listed.contains(entry) {
            assert_eq!(seen, Seen::ONCE, "{entry}");
        } else {
            assert_eq!(seen, Seen::default(), "{entry} was not called");
        }
    }
    assert_eq!(
        watch.sites(),
        [
            ("registration.pin", "ibverbs.ibv_reg_mr"),
            ("registration.unpin", "ibverbs.ibv_dereg_mr"),
        ]
    );
    assert_nothing_leaks(&watch);
}

#[test]
fn each_refusable_call_refused_gives_its_documented_answer_and_leaks_nothing() {
    const ENOMEM: i32 = 12;
    const EIO: i32 = 5;
    let cases = [
        (
            "ibverbs.ibv_get_device_list",
            "ENOMEM",
            Stopped::Errno("ibverbs.ibv_get_device_list", Some(ENOMEM)),
        ),
        (
            "ibverbs.ibv_get_device_list",
            "ENOSYS",
            Stopped::Errno("ibverbs.ibv_get_device_list", Some(38)),
        ),
        (
            "ibverbs.ibv_open_device",
            "ENOMEM",
            Stopped::Errno("ibverbs.ibv_open_device", Some(ENOMEM)),
        ),
        (
            "ibverbs.ibv_open_device",
            "EACCES",
            Stopped::Errno("ibverbs.ibv_open_device", Some(13)),
        ),
        (
            "ibverbs.ibv_open_device",
            "ENODEV",
            Stopped::Errno("ibverbs.ibv_open_device", Some(19)),
        ),
        (
            "ibverbs.ibv_query_device",
            "EIO",
            Stopped::Code("ibverbs.ibv_query_device", EIO),
        ),
        (
            "ibverbs.ibv_alloc_pd",
            "ENOMEM",
            Stopped::Errno("ibverbs.ibv_alloc_pd", Some(ENOMEM)),
        ),
        (
            "ibverbs.ibv_alloc_pd",
            "EIO",
            Stopped::Errno("ibverbs.ibv_alloc_pd", Some(EIO)),
        ),
        (
            "ibverbs.ibv_reg_mr",
            "ENOMEM",
            Stopped::Errno("ibverbs.ibv_reg_mr", Some(ENOMEM)),
        ),
        (
            "ibverbs.ibv_reg_mr",
            "EIO",
            Stopped::Errno("ibverbs.ibv_reg_mr", Some(EIO)),
        ),
    ];
    for (entry, code, expected) in cases {
        let watch = Watch::family("ibverbs");
        watch.refuse(entry, code);
        let w = observed! { observer: watch.clone() };
        let Some(verbs) = verbs(&w) else { return };
        match walk(&verbs) {
            Err(Stopped::NoDevice) => return absent("no RDMA device is listed"),
            stopped => assert_eq!(stopped.err(), Some(expected), "{entry} refused with {code}"),
        }
        assert_eq!(
            watch.of(entry),
            Seen::REFUSED,
            "{entry}: told once, refused, and the function itself never called"
        );
        assert_nothing_leaks(&watch);
    }
}

#[test]
fn the_refusable_entries_are_the_ones_the_cases_above_cover() {
    fn codes<C: LibraryCall>() -> Vec<&'static str> {
        C::CODES.iter().map(|code| code.0).collect()
    }
    assert_eq!(codes::<ibv_get_device_list>(), ["ENOMEM", "ENOSYS"]);
    assert_eq!(codes::<ibv_open_device>(), ["ENOMEM", "EACCES", "ENODEV"]);
    assert_eq!(codes::<ibv_query_device>(), ["EIO"]);
    assert_eq!(codes::<ibv_alloc_pd>(), ["ENOMEM", "EIO"]);
    assert_eq!(codes::<ibv_reg_mr>(), ["ENOMEM", "EIO"]);
    // What undoes a step cannot be refused: a test that tried would leak what the step made.
    assert!(codes::<ibv_free_device_list>().is_empty());
    assert!(codes::<ibv_close_device>().is_empty());
    assert!(codes::<ibv_dealloc_pd>().is_empty());
    // But for a deregistration asked for by name, which answers `EBUSY` and keeps the region.
    assert_eq!(codes::<ibv_dereg_mr>(), ["EBUSY"]);
}

#[test]
fn an_entry_a_table_may_lack_is_asked_for_and_one_entry_is_kept_for_a_drop() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let Some(verbs) = verbs(&w) else { return };
    // This machine's library has the 1.8 node; an older one answers `None` here.
    let newer = verbs.offered::<ibv_reg_mr_iova2>();
    let node = Ibverbs::open(&w).expect("resolved above").version();
    assert!(
        newer.is_some(),
        "libibverbs at {node:?} has ibv_reg_mr_iova2"
    );
    // What an owner keeps for its drop: one entry and the world, the size of one pointer here.
    let dereg = verbs.only::<ibv_dereg_mr>();
    assert_eq!(size_of_val(&dereg), size_of::<usize>() + size_of_val(&w));
    assert_eq!(
        watch.of("ibverbs.ibv_dereg_mr"),
        Seen::default(),
        "nothing was called"
    );
}
