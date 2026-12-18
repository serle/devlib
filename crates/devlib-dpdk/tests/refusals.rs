//! Every call of the family a test can refuse, refused with each failure its entry lists: the
//! caller gets the answer the entry documents, in the place it documents (a negated errno, or
//! a marker with the code in `rte_errno`, or a marker alone), the arguments are left as the
//! entry says, and DPDK itself is never called.
//!
//! The library is the installed one, loaded and resolved; the EAL is never started, since no
//! call reaches it. Where DPDK is absent, the test says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::ffi::{c_int, c_void};
use core::ptr::{null, null_mut};

use common::{Bound, dpdk};
use devlib::test_util::Watch;
use devlib_dpdk::{self as dp, abi, errno, per_lcore__lcore_id, per_lcore__rte_errno};
use worldports::{LibraryCall, World};
use worldports_host::observed;

/// What a refused call answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Got {
    Int(c_int),
    Null(bool),
    Word(u64),
}

/// Where an entry reports a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// The answer is the negated code.
    Negated,
    /// The answer is -1, and the code is in `rte_errno`.
    MinusOneWord,
    /// The answer is null, and the code is in `rte_errno`.
    NullWord,
    /// The answer is this marker, and there is no code.
    Marker(Got),
}

/// What `rte_errno` holds before each call, so that a write to it shows.
const UNTOUCHED: c_int = 4242;

struct Case<W: World> {
    entry: &'static str,
    codes: &'static [worldports::Code],
    form: Form,
    call: fn(&Bound<W>) -> Got,
}

fn case<C: LibraryCall, W: World>(form: Form, call: fn(&Bound<W>) -> Got) -> Case<W> {
    Case {
        entry: C::ENTRY,
        codes: C::CODES,
        form,
        call,
    }
}

unsafe extern "C" fn never_launched(_: *mut c_void) -> c_int {
    0
}

unsafe extern "C" fn rx_never_added(
    _: u16,
    _: u16,
    _: *mut *mut abi::rte_mbuf,
    nb: u16,
    _: u16,
    _: *mut c_void,
) -> u16 {
    nb
}

unsafe extern "C" fn tx_never_added(
    _: u16,
    _: u16,
    _: *mut *mut abi::rte_mbuf,
    nb: u16,
    _: *mut c_void,
) -> u16 {
    nb
}

/// A structure filled with ones, to see what a refused call leaves of it.
fn ones<T>() -> T {
    let mut value = core::mem::MaybeUninit::<T>::uninit();
    // SAFETY: the bytes are the value's own.
    unsafe {
        value
            .as_mut_ptr()
            .cast::<u8>()
            .write_bytes(0xff, size_of::<T>())
    };
    // SAFETY: only used with C structures of integers and pointers, which any bytes fill.
    unsafe { value.assume_init() }
}

fn bytes<T>(value: &T) -> &[u8] {
    // SAFETY: only used with values written whole by `ones` or by zeroing.
    unsafe { core::slice::from_raw_parts(core::ptr::from_ref(value).cast::<u8>(), size_of::<T>()) }
}

fn untouched<T>(value: &T) -> bool {
    bytes(value).iter().all(|b| *b == 0xff)
}

fn zeroed<T>(value: &T) -> bool {
    bytes(value).iter().all(|b| *b == 0)
}

// Every call below is refused before DPDK is reached: no argument is read, and none of the
// states the C functions need (a started EAL, a port, a pool) exists or is needed.

fn environment<W: World>() -> Vec<Case<W>> {
    use Form::{Marker, MinusOneWord, Negated};
    vec![
        case::<dp::rte_eal_init, W>(MinusOneWord, |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eal_init(0, null_mut()) })
        }),
        case::<dp::rte_eal_remote_launch, W>(Negated, |d| {
            let mut arg = 7_u64;
            // SAFETY: refused, so not made.
            let got = unsafe { d.rte_eal_remote_launch(never_launched, (&raw mut arg).cast(), 1) };
            assert_eq!(arg, 7);
            Got::Int(got)
        }),
        case::<dp::rte_thread_register, W>(MinusOneWord, |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_thread_register() })
        }),
        case::<dp::rte_extmem_register, W>(MinusOneWord, |d| {
            let mut iovas = [u64::MAX; 2];
            // SAFETY: refused, so not made.
            let got =
                unsafe { d.rte_extmem_register(null_mut(), 8192, iovas.as_mut_ptr(), 2, 4096) };
            assert_eq!(iovas, [u64::MAX; 2]);
            Got::Int(got)
        }),
        case::<dp::rte_dev_dma_map, W>(MinusOneWord, |d| {
            let mut memory = [0xff_u8; 16];
            // SAFETY: refused, so not made: a null device would crash the real function.
            let got = unsafe { d.rte_dev_dma_map(null_mut(), memory.as_mut_ptr().cast(), 0, 16) };
            assert!(untouched(&memory));
            Got::Int(got)
        }),
        case::<dp::rte_mem_virt2phy, W>(Marker(Got::Word(u64::MAX)), |d| {
            // SAFETY: refused, so not made.
            Got::Word(unsafe { d.rte_mem_virt2phy(null()) })
        }),
        case::<dp::rte_mem_virt2iova, W>(Marker(Got::Word(u64::MAX)), |d| {
            // SAFETY: refused, so not made.
            Got::Word(unsafe { d.rte_mem_virt2iova(null()) })
        }),
    ]
}

fn pools<W: World>() -> Vec<Case<W>> {
    use Form::{MinusOneWord, NullWord};
    vec![
        case::<dp::rte_pktmbuf_pool_create, W>(NullWord, |d| {
            // SAFETY: refused, so not made.
            Got::Null(
                unsafe { d.rte_pktmbuf_pool_create(c"refused".as_ptr(), 63, 0, 0, 2176, -1) }
                    .is_null(),
            )
        }),
        case::<dp::rte_pktmbuf_pool_create_extbuf, W>(NullWord, |d| {
            let memory: abi::rte_pktmbuf_extmem = ones();
            // SAFETY: refused, so not made.
            let pool = unsafe {
                d.rte_pktmbuf_pool_create_extbuf(
                    c"refused".as_ptr(),
                    63,
                    0,
                    0,
                    2176,
                    -1,
                    &raw const memory,
                    1,
                )
            };
            Got::Null(pool.is_null())
        }),
        case::<dp::rte_mbuf_dynfield_register, W>(MinusOneWord, |d| {
            let field = abi::rte_mbuf_dynfield::new(c"devlib.refused", 8, 8);
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_mbuf_dynfield_register(&raw const field) })
        }),
        case::<dp::rte_mbuf_dynfield_register_offset, W>(MinusOneWord, |d| {
            let field = abi::rte_mbuf_dynfield::new(c"devlib.refused", 8, 8);
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_mbuf_dynfield_register_offset(&raw const field, 96) })
        }),
        case::<dp::rte_mbuf_dynfield_lookup, W>(MinusOneWord, |d| {
            let mut field: abi::rte_mbuf_dynfield = ones();
            // SAFETY: refused, so not made.
            let got =
                unsafe { d.rte_mbuf_dynfield_lookup(c"devlib.refused".as_ptr(), &raw mut field) };
            assert!(untouched(&field));
            Got::Int(got)
        }),
        case::<dp::rte_mbuf_dynflag_register, W>(MinusOneWord, |d| {
            let flag = abi::rte_mbuf_dynflag::new(c"devlib.refused");
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_mbuf_dynflag_register(&raw const flag) })
        }),
        case::<dp::rte_mbuf_dynflag_lookup, W>(MinusOneWord, |d| {
            let mut flag: abi::rte_mbuf_dynflag = ones();
            // SAFETY: refused, so not made.
            let got =
                unsafe { d.rte_mbuf_dynflag_lookup(c"devlib.refused".as_ptr(), &raw mut flag) };
            assert!(untouched(&flag));
            Got::Int(got)
        }),
        case::<dp::rte_mbuf_dyn_rx_timestamp_register, W>(MinusOneWord, |d| {
            let (mut offset, mut flag) = (77, 77);
            // SAFETY: refused, so not made.
            let got =
                unsafe { d.rte_mbuf_dyn_rx_timestamp_register(&raw mut offset, &raw mut flag) };
            assert_eq!((offset, flag), (77, 77));
            Got::Int(got)
        }),
    ]
}

fn ports<W: World>() -> Vec<Case<W>> {
    use Form::Negated;
    vec![
        case::<dp::rte_eth_dev_get_port_by_name, W>(Negated, |d| {
            let mut port = 77;
            // SAFETY: refused, so not made.
            let got =
                unsafe { d.rte_eth_dev_get_port_by_name(c"net_null0".as_ptr(), &raw mut port) };
            assert_eq!(port, 77);
            Got::Int(got)
        }),
        case::<dp::rte_eth_dev_info_get, W>(Negated, |d| {
            let mut info: abi::rte_eth_dev_info = ones();
            // SAFETY: refused, so not made.
            let got = unsafe { d.rte_eth_dev_info_get(0, &raw mut info) };
            assert!(
                zeroed(&info),
                "a failure leaves zeros, and so does a refusal"
            );
            Got::Int(got)
        }),
        case::<dp::rte_eth_dev_configure, W>(Negated, |d| {
            let conf = abi::rte_eth_conf::default();
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_dev_configure(0, 1, 1, &raw const conf) })
        }),
        case::<dp::rte_eth_rx_queue_setup, W>(Negated, |d| {
            let mut pool = [0xff_u8; 64];
            // SAFETY: refused, so not made.
            let got =
                unsafe { d.rte_eth_rx_queue_setup(0, 0, 64, 0, null(), pool.as_mut_ptr().cast()) };
            assert!(untouched(&pool));
            Got::Int(got)
        }),
        case::<dp::rte_eth_tx_queue_setup, W>(Negated, |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_tx_queue_setup(0, 0, 64, 0, null()) })
        }),
        // SAFETY: refused, so not made.
        case::<dp::rte_eth_dev_start, W>(Negated, |d| Got::Int(unsafe { d.rte_eth_dev_start(0) })),
        case::<dp::rte_eth_dev_default_mac_addr_set, W>(Negated, |d| {
            let mut address: abi::rte_ether_addr = ones();
            // SAFETY: refused, so not made.
            let got = unsafe { d.rte_eth_dev_default_mac_addr_set(0, &raw mut address) };
            assert!(untouched(&address));
            Got::Int(got)
        }),
        case::<dp::rte_eth_dev_set_mc_addr_list, W>(Negated, |d| {
            let mut addresses: [abi::rte_ether_addr; 2] = ones();
            // SAFETY: refused, so not made.
            let got = unsafe { d.rte_eth_dev_set_mc_addr_list(0, addresses.as_mut_ptr(), 2) };
            assert!(untouched(&addresses));
            Got::Int(got)
        }),
        case::<dp::rte_eth_dev_set_mtu, W>(Negated, |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_dev_set_mtu(0, 1500) })
        }),
        case::<dp::rte_eth_promiscuous_enable, W>(Negated, |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_promiscuous_enable(0) })
        }),
        case::<dp::rte_eth_promiscuous_disable, W>(Negated, |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_promiscuous_disable(0) })
        }),
        case::<dp::rte_eth_allmulticast_enable, W>(Negated, |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_allmulticast_enable(0) })
        }),
        case::<dp::rte_eth_allmulticast_disable, W>(Negated, |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_allmulticast_disable(0) })
        }),
        case::<dp::rte_eth_link_get_nowait, W>(Negated, |d| {
            let mut link: abi::rte_eth_link = ones();
            // SAFETY: refused, so not made.
            let got = unsafe { d.rte_eth_link_get_nowait(0, &raw mut link) };
            assert!(untouched(&link));
            Got::Int(got)
        }),
        case::<dp::rte_eth_stats_get, W>(Negated, |d| {
            let mut stats: abi::rte_eth_stats = ones();
            // SAFETY: refused, so not made.
            let got = unsafe { d.rte_eth_stats_get(0, &raw mut stats) };
            assert!(
                zeroed(&stats),
                "a failure leaves zeros, and so does a refusal"
            );
            Got::Int(got)
        }),
        case::<dp::rte_eth_dev_rss_hash_update, W>(Negated, |d| {
            let mut conf: abi::rte_eth_rss_conf = ones();
            // SAFETY: refused, so not made.
            let got = unsafe { d.rte_eth_dev_rss_hash_update(0, &raw mut conf) };
            assert!(untouched(&conf));
            Got::Int(got)
        }),
        case::<dp::rte_eth_dev_rss_hash_conf_get, W>(Negated, |d| {
            let mut conf: abi::rte_eth_rss_conf = ones();
            // SAFETY: refused, so not made.
            let got = unsafe { d.rte_eth_dev_rss_hash_conf_get(0, &raw mut conf) };
            assert!(untouched(&conf));
            Got::Int(got)
        }),
        case::<dp::rte_eth_dev_rss_reta_update, W>(Negated, |d| {
            let mut table: abi::rte_eth_rss_reta_entry64 = ones();
            // SAFETY: refused, so not made.
            let got = unsafe { d.rte_eth_dev_rss_reta_update(0, &raw mut table, 64) };
            assert!(untouched(&table));
            Got::Int(got)
        }),
        case::<dp::rte_eth_dev_rss_reta_query, W>(Negated, |d| {
            let mut table: abi::rte_eth_rss_reta_entry64 = ones();
            // SAFETY: refused, so not made.
            let got = unsafe { d.rte_eth_dev_rss_reta_query(0, &raw mut table, 64) };
            assert!(untouched(&table));
            Got::Int(got)
        }),
    ]
}

fn queues<W: World>() -> Vec<Case<W>> {
    use Form::{Marker, Negated, NullWord};
    vec![
        case::<dp::rte_eth_add_rx_callback, W>(NullWord, |d| {
            let mut word = 7_u64;
            // SAFETY: refused, so not made.
            let callback =
                unsafe { d.rte_eth_add_rx_callback(0, 0, rx_never_added, (&raw mut word).cast()) };
            assert_eq!(word, 7);
            Got::Null(callback.is_null())
        }),
        case::<dp::rte_eth_add_tx_callback, W>(NullWord, |d| {
            let mut word = 7_u64;
            // SAFETY: refused, so not made.
            let callback =
                unsafe { d.rte_eth_add_tx_callback(0, 0, tx_never_added, (&raw mut word).cast()) };
            assert_eq!(word, 7);
            Got::Null(callback.is_null())
        }),
        case::<dp::rte_eth_tx_done_cleanup, W>(Negated, |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_tx_done_cleanup(0, 0, 0) })
        }),
        case::<dp::rte_eth_dev_rx_intr_enable, W>(Negated, |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_dev_rx_intr_enable(0, 0) })
        }),
        case::<dp::rte_eth_dev_rx_intr_disable, W>(Negated, |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_dev_rx_intr_disable(0, 0) })
        }),
        case::<dp::rte_eth_dev_rx_intr_ctl_q, W>(Negated, |d| {
            let mut word = 7_u64;
            // SAFETY: refused, so not made.
            let got = unsafe { d.rte_eth_dev_rx_intr_ctl_q(0, 0, -1, 1, (&raw mut word).cast()) };
            assert_eq!(word, 7);
            Got::Int(got)
        }),
        case::<dp::rte_eth_dev_rx_intr_ctl_q_get_fd, W>(Marker(Got::Int(-1)), |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_dev_rx_intr_ctl_q_get_fd(0, 0) })
        }),
        case::<dp::rx_burst, W>(Marker(Got::Word(0)), |d| {
            let mut packets = [null_mut(); 4];
            // SAFETY: refused, so the body never runs and no port's row is read.
            let got = unsafe { d.rx_burst(0, 0, &mut packets) };
            assert!(packets.iter().all(|p| p.is_null()));
            Got::Word(u64::from(got))
        }),
        case::<dp::tx_burst, W>(Marker(Got::Word(0)), |d| {
            let mut headers: [abi::rte_mbuf; 2] = ones();
            let mut packets = [&raw mut headers[0], &raw mut headers[1]];
            let before = packets;
            // SAFETY: refused, so the body never runs: none of these is taken.
            let got = unsafe { d.tx_burst(0, 0, &mut packets) };
            assert_eq!(
                packets, before,
                "a refused send leaves every packet the caller's"
            );
            assert!(untouched(&headers));
            Got::Word(u64::from(got))
        }),
        case::<dp::alloc_bulk, W>(Negated, |d| {
            let lcore = per_lcore__lcore_id::resolve(d.world()).expect("the word is found");
            let mut packets = [null_mut(); 4];
            // SAFETY: refused, so the body never runs and the null pool is never read.
            let got = unsafe { d.alloc_bulk(&lcore, null_mut(), &mut packets) };
            assert!(packets.iter().all(|p| p.is_null()), "all or none");
            Got::Int(got)
        }),
    ]
}

fn time_and_flows<W: World>() -> Vec<Case<W>> {
    use Form::{Negated, NullWord};
    vec![
        case::<dp::rte_eth_read_clock, W>(Negated, |d| {
            let clock = d
                .offered::<dp::rte_eth_read_clock>()
                .expect("DPDK 25.11 has it");
            let mut ticks = 77;
            // SAFETY: refused, so not made.
            let got = unsafe { clock.rte_eth_read_clock(0, &raw mut ticks) };
            assert_eq!(ticks, 77);
            Got::Int(got)
        }),
        case::<dp::rte_eth_timesync_enable, W>(Negated, |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_timesync_enable(0) })
        }),
        case::<dp::rte_eth_timesync_disable, W>(Negated, |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_timesync_disable(0) })
        }),
        case::<dp::rte_eth_timesync_read_time, W>(Negated, |d| {
            let mut time: abi::timespec = ones();
            // SAFETY: refused, so not made.
            let got = unsafe { d.rte_eth_timesync_read_time(0, &raw mut time) };
            assert!(untouched(&time));
            Got::Int(got)
        }),
        case::<dp::rte_eth_timesync_write_time, W>(Negated, |d| {
            let time = abi::timespec::default();
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_timesync_write_time(0, &raw const time) })
        }),
        case::<dp::rte_eth_timesync_adjust_time, W>(Negated, |d| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { d.rte_eth_timesync_adjust_time(0, 1) })
        }),
        case::<dp::rte_eth_timesync_adjust_freq, W>(Negated, |d| {
            let adjust = d
                .offered::<dp::rte_eth_timesync_adjust_freq>()
                .expect("DPDK 25.11 has it");
            // SAFETY: refused, so not made.
            Got::Int(unsafe { adjust.rte_eth_timesync_adjust_freq(0, 1) })
        }),
        case::<dp::rte_eth_timesync_read_rx_timestamp, W>(Negated, |d| {
            let mut time: abi::timespec = ones();
            // SAFETY: refused, so not made.
            let got = unsafe { d.rte_eth_timesync_read_rx_timestamp(0, &raw mut time, 0) };
            assert!(untouched(&time));
            Got::Int(got)
        }),
        case::<dp::rte_eth_timesync_read_tx_timestamp, W>(Negated, |d| {
            let mut time: abi::timespec = ones();
            // SAFETY: refused, so not made.
            let got = unsafe { d.rte_eth_timesync_read_tx_timestamp(0, &raw mut time) };
            assert!(untouched(&time));
            Got::Int(got)
        }),
        case::<dp::rte_flow_validate, W>(Negated, |d| {
            let (attr, mut error) = (
                abi::rte_flow_attr::default(),
                abi::rte_flow_error::default(),
            );
            // SAFETY: refused, so not made.
            let got =
                unsafe { d.rte_flow_validate(0, &raw const attr, null(), null(), &raw mut error) };
            assert!(
                zeroed(&error),
                "a refused flow call leaves the error as it was: no message"
            );
            Got::Int(got)
        }),
        case::<dp::rte_flow_create, W>(NullWord, |d| {
            let (attr, mut error) = (
                abi::rte_flow_attr::default(),
                abi::rte_flow_error::default(),
            );
            // SAFETY: refused, so not made.
            let flow =
                unsafe { d.rte_flow_create(0, &raw const attr, null(), null(), &raw mut error) };
            assert!(zeroed(&error));
            Got::Null(flow.is_null())
        }),
    ]
}

/// Refuses `case`'s entry with each of its codes, and checks the answer, `rte_errno`, and that
/// the world was told once and the function never called.
fn refuse_each(
    case: &Case<impl World>,
    make: impl Fn(&'static str, &'static str) -> usize,
) -> usize {
    assert!(
        !case.codes.is_empty(),
        "{}: a refusable entry lists a code",
        case.entry
    );
    case.codes.iter().map(|code| make(case.entry, code.0)).sum()
}

#[test]
fn each_refusable_call_refused_gives_its_documented_answer_and_changes_nothing_else() {
    let mut entries = 0;
    let mut refusals = 0;
    // The cases are built per world type, so the walk is written once, as a macro over them.
    macro_rules! walk {
        ($cases:expr) => {
            for case in $cases {
                entries += 1;
                refusals += refuse_each(&case, |entry, name| {
                    let watch = Watch::family("dpdk");
                    watch.refuse(entry, name);
                    let w = observed! { observer: watch.clone() };
                    let Some(d) = dpdk(&w) else { return 0 };
                    let number = case
                        .codes
                        .iter()
                        .find(|c| c.0 == name)
                        .expect("listed")
                        .1
                        .get();
                    let word = per_lcore__rte_errno::resolve(&w).expect("the word is found");
                    // SAFETY: the word is this thread's own, and DPDK is not running.
                    unsafe { word.as_ptr().write(UNTOUCHED) };
                    let got = (case.call)(&d);
                    let left = errno(&w).expect("the word is found");
                    match case.form {
                        Form::Negated => {
                            assert_eq!(got, Got::Int(-number), "{entry} refused with {name}");
                            assert_eq!(left, UNTOUCHED, "{entry}: the code is in the answer alone");
                        }
                        Form::MinusOneWord => {
                            assert_eq!(got, Got::Int(-1), "{entry} refused with {name}");
                            assert_eq!(left, number, "{entry}: the code is in rte_errno");
                        }
                        Form::NullWord => {
                            assert_eq!(got, Got::Null(true), "{entry} refused with {name}");
                            assert_eq!(left, number, "{entry}: the code is in rte_errno");
                        }
                        Form::Marker(marker) => {
                            assert_eq!((got, name), (marker, "FAILED"), "{entry}");
                            assert_eq!(left, UNTOUCHED, "{entry}: there is no code to leave");
                        }
                    }
                    let seen = watch.of(entry);
                    assert_eq!(
                        (seen.entered, seen.refused, seen.succeeded, seen.failed),
                        (1, 1, 0, 0),
                        "{entry}: told once, refused, and the function itself never called"
                    );
                    // Loading the library asks its version once per process; nothing else runs.
                    let others = watch
                        .all()
                        .into_keys()
                        .filter(|e| *e != entry && *e != "dpdk.rte_version")
                        .count();
                    assert_eq!(others, 0, "{entry}: nothing else was called");
                    1
                });
            }
        };
    }
    walk!(environment());
    walk!(pools());
    walk!(ports());
    walk!(queues());
    walk!(time_and_flows());
    if refusals == 0 {
        return;
    }
    assert_eq!(
        entries, 55,
        "every entry of the catalogue that lists a failure"
    );
    assert_eq!(refusals, 122, "each with every code it lists");
}

#[test]
fn what_undoes_a_step_or_only_reads_cannot_be_refused() {
    fn codes<C: LibraryCall>() -> usize {
        C::CODES.len()
    }
    // What frees, closes, stops or removes: a test that refused it would leak what the step
    // made, or stand for a state the real failure does not leave (a failed close has still
    // released the port). Each row says `undoes: true`, which the catalogue refuses beside a
    // code a test may ask for.
    assert_eq!(codes::<dp::rte_eal_cleanup>(), 0);
    assert_eq!(codes::<dp::rte_thread_unregister>(), 0);
    assert_eq!(codes::<dp::rte_extmem_unregister>(), 0);
    assert_eq!(codes::<dp::rte_extmem_detach>(), 0);
    assert_eq!(codes::<dp::rte_dev_dma_unmap>(), 0);
    assert_eq!(codes::<dp::rte_mempool_free>(), 0);
    assert_eq!(codes::<dp::rte_pktmbuf_free_bulk>(), 0);
    assert_eq!(codes::<dp::rte_eth_dev_stop>(), 0);
    assert_eq!(codes::<dp::rte_eth_dev_rx_queue_stop>(), 0);
    assert_eq!(codes::<dp::rte_eth_dev_close>(), 0);
    assert_eq!(codes::<dp::rte_eth_remove_rx_callback>(), 0);
    assert_eq!(codes::<dp::rte_eth_remove_tx_callback>(), 0);
    assert_eq!(codes::<dp::rte_flow_destroy>(), 0);
    assert_eq!(codes::<dp::rte_flow_flush>(), 0);
    // What fails only by misuse: no surroundings cause it.
    assert_eq!(codes::<dp::rte_extmem_attach>(), 0);
    assert_eq!(codes::<dp::rte_eth_macaddr_get>(), 0);
    // `rte_epoll_wait` waits again after a signal, so nothing outside the program ends it.
    assert_eq!(codes::<dp::rte_epoll_wait>(), 0);
    // What cannot fail.
    assert_eq!(codes::<dp::rte_eal_process_type>(), 0);
    assert_eq!(codes::<dp::rte_eal_iova_mode>(), 0);
    assert_eq!(codes::<dp::rte_lcore_count>(), 0);
    assert_eq!(codes::<dp::rte_eal_wait_lcore>(), 0);
    assert_eq!(codes::<dp::rte_mempool_avail_count>(), 0);
    assert_eq!(codes::<dp::rte_mempool_in_use_count>(), 0);
    assert_eq!(codes::<dp::rte_mempool_mem_iter>(), 0);
    assert_eq!(codes::<dp::rte_eth_dev_count_avail>(), 0);
    assert_eq!(codes::<dp::rte_eth_dev_socket_id>(), 0);
    assert_eq!(codes::<dp::rte_eth_call_rx_callbacks>(), 0);
    assert_eq!(codes::<dp::rte_eth_call_tx_callbacks>(), 0);
    // 56 refusable and these 28 are the catalogue's 84 calls.
    assert_eq!(
        dp::Dpdk::ENTRIES.len(),
        81 + 2 + 2,
        "functions, globals, thread-locals"
    );
}

/// A call that hands the caller something to give back can never be made and then reported
/// as failed: its row must say so, and nothing else stops an observer from asking for that.
#[test]
fn every_row_that_makes_a_handle_moves_ownership() {
    // What a function of this library returns when it has made something.
    const MADE: &[&str] = &[
        "*mut rte_mempool",
        "*const rte_eth_rxtx_callback",
        "*mut rte_flow",
    ];
    let makes = |row: &&devlib::abi::Prototype| MADE.contains(&row.returned);
    let makers: Vec<_> = dp::Dpdk::PROTOTYPES.iter().filter(makes).collect();
    for row in &makers {
        assert!(
            row.moves_ownership,
            "{} makes a handle: were it made and then reported as failed, the caller would \
             leak it, so its row says `moves_ownership: true`",
            row.name
        );
    }
    assert_eq!(makers.len(), 5, "the rows that make a handle");
    let undo = dp::Dpdk::PROTOTYPES.iter().filter(|row| row.undoes);
    assert_eq!(undo.count(), 14, "the rows that undo a step");
}
