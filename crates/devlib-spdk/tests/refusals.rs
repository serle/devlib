//! Every call of the family a test can refuse, refused with each failure its entry lists: the
//! caller gets the answer the entry documents (a negated errno, or for the failure with no
//! reason the entry's marker: null, a bare -1, all bits set), the arguments are left as they
//! were, a callback given to the call never runs, and SPDK itself is never called.
//!
//! The library is the installed one, loaded and resolved; the env layer is never started,
//! since no call reaches it. Where SPDK is absent, the test says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::ffi::{c_int, c_void};
use core::ptr::null;
use core::sync::atomic::{AtomicU32, Ordering};

use common::{Bound, spdk};
use devlib::test_util::Watch;
use devlib_spdk::{self as sp, abi};
use worldports::{LibraryCall, World};
use worldports_host::observed;

/// What a refused call answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Got {
    Int(c_int),
    Null(bool),
    Word(u64),
}

struct Case<W: World> {
    entry: &'static str,
    codes: &'static [worldports::Code],
    /// What the entry answers for the failure with no reason, where it lists it.
    marker: Option<Got>,
    call: fn(&Bound<W>) -> Got,
}

fn case<C: LibraryCall, W: World>(marker: Option<Got>, call: fn(&Bound<W>) -> Got) -> Case<W> {
    Case {
        entry: C::ENTRY,
        codes: C::CODES,
        marker,
        call,
    }
}

/// How often a callback given to a refused call ran: never.
static RAN: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" fn done(_: *mut c_void, _: *const abi::spdk_nvme_cpl) {
    RAN.fetch_add(1, Ordering::Relaxed);
}

unsafe extern "C" fn asked(
    _: *mut c_void,
    _: *const abi::spdk_nvme_transport_id,
    _: *mut abi::spdk_nvme_ctrlr_opts,
) -> bool {
    RAN.fetch_add(1, Ordering::Relaxed);
    false
}

unsafe extern "C" fn attached(
    _: *mut c_void,
    _: *const abi::spdk_nvme_transport_id,
    _: *mut abi::spdk_nvme_ctrlr,
    _: *const abi::spdk_nvme_ctrlr_opts,
) {
    RAN.fetch_add(1, Ordering::Relaxed);
}

unsafe extern "C" fn removed(_: *mut c_void, _: *mut abi::spdk_nvme_ctrlr) {
    RAN.fetch_add(1, Ordering::Relaxed);
}

unsafe extern "C" fn finished(_: *mut abi::spdk_bdev_io, _: bool, _: *mut c_void) {
    RAN.fetch_add(1, Ordering::Relaxed);
}

unsafe extern "C" fn told(_: abi::spdk_bdev_event_type, _: *mut abi::spdk_bdev, _: *mut c_void) {
    RAN.fetch_add(1, Ordering::Relaxed);
}

unsafe extern "C" fn made(_: *mut abi::spdk_thread) -> c_int {
    RAN.fetch_add(1, Ordering::Relaxed);
    0
}

/// A handle no call here reaches: every call is refused before SPDK is.
fn never<T>() -> *mut T {
    core::ptr::without_provenance_mut(0x1000)
}

// Every call below is refused before SPDK is reached: no argument is read, and none of the
// states the C functions need (a started env layer, a controller, a pair) exists.

fn env_layer<W: World>() -> Vec<Case<W>> {
    vec![
        case::<sp::spdk_env_init, W>(Some(Got::Int(-1)), |s| {
            let opts = abi::spdk_env_opts::sized();
            // SAFETY: refused, so not made.
            Got::Int(unsafe { s.spdk_env_init(&raw const opts) })
        }),
        case::<sp::spdk_env_dpdk_post_init, W>(Some(Got::Int(-1)), |s| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { s.spdk_env_dpdk_post_init(false) })
        }),
        case::<sp::spdk_zmalloc, W>(Some(Got::Null(true)), |s| {
            let mut unused = u64::MAX;
            // SAFETY: refused, so not made: a non-null `unused` is never read.
            let got = unsafe { s.spdk_zmalloc(4096, 4096, &raw mut unused, -1, 1) };
            assert_eq!(unused, u64::MAX);
            Got::Null(got.is_null())
        }),
        case::<sp::spdk_mem_register, W>(None, |s| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { s.spdk_mem_register(never(), 1 << 21) })
        }),
        case::<sp::spdk_vtophys, W>(Some(Got::Word(u64::MAX)), |s| {
            let mut size = 4096_u64;
            // SAFETY: refused, so not made.
            let got = unsafe { s.spdk_vtophys(never::<c_void>().cast_const(), &raw mut size) };
            assert_eq!(size, 4096);
            Got::Word(got)
        }),
    ]
}

fn attaching<W: World>() -> Vec<Case<W>> {
    vec![
        case::<sp::spdk_nvme_connect, W>(Some(Got::Null(true)), |s| {
            let trid = abi::spdk_nvme_transport_id::default();
            // SAFETY: refused, so not made.
            Got::Null(unsafe { s.spdk_nvme_connect(&raw const trid, null(), 0) }.is_null())
        }),
        case::<sp::spdk_nvme_probe, W>(Some(Got::Int(-1)), |s| {
            let trid = abi::spdk_nvme_transport_id::default();
            let mut ctx = 7_u64;
            // SAFETY: refused, so not made, and no callback runs.
            let got = unsafe {
                s.spdk_nvme_probe(
                    &raw const trid,
                    (&raw mut ctx).cast(),
                    Some(asked),
                    Some(attached),
                    Some(removed),
                )
            };
            assert_eq!(ctx, 7);
            Got::Int(got)
        }),
        case::<sp::spdk_nvme_ctrlr_get_ns, W>(Some(Got::Null(true)), |s| {
            // SAFETY: refused, so not made.
            Got::Null(unsafe { s.spdk_nvme_ctrlr_get_ns(never(), 1) }.is_null())
        }),
        case::<sp::spdk_nvme_ctrlr_reserve_cmb, W>(None, |s| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { s.spdk_nvme_ctrlr_reserve_cmb(never()) })
        }),
        case::<sp::spdk_nvme_ctrlr_map_cmb, W>(Some(Got::Null(true)), |s| {
            let mut size = usize::MAX;
            // SAFETY: refused, so not made.
            let got = unsafe { s.spdk_nvme_ctrlr_map_cmb(never(), &raw mut size) };
            assert_eq!(size, usize::MAX, "a refused map stores no size");
            Got::Null(got.is_null())
        }),
        case::<sp::spdk_nvme_ctrlr_alloc_io_qpair, W>(Some(Got::Null(true)), |s| {
            // SAFETY: refused, so not made.
            Got::Null(unsafe { s.spdk_nvme_ctrlr_alloc_io_qpair(never(), null(), 0) }.is_null())
        }),
    ]
}

fn commands<W: World>() -> Vec<Case<W>> {
    vec![
        case::<sp::spdk_nvme_ns_cmd_read, W>(None, |s| {
            let (mut block, mut arg) = ([0xff_u8; 512], 7_u64);
            // SAFETY: refused, so not made.
            let got = unsafe {
                s.spdk_nvme_ns_cmd_read(
                    never(),
                    never(),
                    block.as_mut_ptr().cast(),
                    0,
                    1,
                    done,
                    (&raw mut arg).cast(),
                    0,
                )
            };
            assert!(block.iter().all(|b| *b == 0xff) && arg == 7);
            Got::Int(got)
        }),
        case::<sp::spdk_nvme_ns_cmd_write, W>(None, |s| {
            let (mut block, mut arg) = ([0xff_u8; 512], 7_u64);
            // SAFETY: refused, so not made.
            let got = unsafe {
                s.spdk_nvme_ns_cmd_write(
                    never(),
                    never(),
                    block.as_mut_ptr().cast(),
                    0,
                    1,
                    done,
                    (&raw mut arg).cast(),
                    0,
                )
            };
            assert!(block.iter().all(|b| *b == 0xff) && arg == 7);
            Got::Int(got)
        }),
        case::<sp::spdk_nvme_ns_cmd_read_ext, W>(None, |s| {
            let (mut block, mut arg) = ([0xff_u8; 512], 7_u64);
            let mut opts = abi::spdk_nvme_ns_cmd_ext_io_opts::sized();
            // SAFETY: refused, so not made.
            let got = unsafe {
                s.spdk_nvme_ns_cmd_read_ext(
                    never(),
                    never(),
                    block.as_mut_ptr().cast(),
                    0,
                    1,
                    done,
                    (&raw mut arg).cast(),
                    &raw mut opts,
                )
            };
            assert!(block.iter().all(|b| *b == 0xff) && arg == 7);
            Got::Int(got)
        }),
        case::<sp::spdk_nvme_ns_cmd_write_ext, W>(None, |s| {
            let (mut block, mut arg) = ([0xff_u8; 512], 7_u64);
            let mut opts = abi::spdk_nvme_ns_cmd_ext_io_opts::sized();
            // SAFETY: refused, so not made.
            let got = unsafe {
                s.spdk_nvme_ns_cmd_write_ext(
                    never(),
                    never(),
                    block.as_mut_ptr().cast(),
                    0,
                    1,
                    done,
                    (&raw mut arg).cast(),
                    &raw mut opts,
                )
            };
            assert!(block.iter().all(|b| *b == 0xff) && arg == 7);
            Got::Int(got)
        }),
        case::<sp::spdk_nvme_ns_cmd_flush, W>(None, |s| {
            let mut arg = 7_u64;
            // SAFETY: refused, so not made.
            let got =
                unsafe { s.spdk_nvme_ns_cmd_flush(never(), never(), done, (&raw mut arg).cast()) };
            assert_eq!(arg, 7);
            Got::Int(got)
        }),
        case::<sp::spdk_nvme_qpair_process_completions, W>(None, |s| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { s.spdk_nvme_qpair_process_completions(never(), 0) })
        }),
        case::<sp::spdk_nvme_ctrlr_process_admin_completions, W>(None, |s| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { s.spdk_nvme_ctrlr_process_admin_completions(never()) })
        }),
        case::<sp::spdk_nvme_ctrlr_cmd_admin_raw, W>(None, |s| {
            let mut cmd = abi::spdk_nvme_cmd::default();
            // SAFETY: refused, so not made.
            let got = unsafe {
                s.spdk_nvme_ctrlr_cmd_admin_raw(
                    never(),
                    &raw mut cmd,
                    core::ptr::null_mut(),
                    0,
                    done,
                    core::ptr::null_mut(),
                )
            };
            Got::Int(got)
        }),
        case::<sp::spdk_nvme_ctrlr_reset, W>(Some(Got::Int(-1)), |s| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { s.spdk_nvme_ctrlr_reset(never()) })
        }),
        case::<sp::spdk_nvme_ctrlr_disconnect, W>(None, |s| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { s.spdk_nvme_ctrlr_disconnect(never()) })
        }),
        case::<sp::spdk_nvme_ctrlr_reconnect_io_qpair, W>(None, |s| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { s.spdk_nvme_ctrlr_reconnect_io_qpair(never()) })
        }),
    ]
}

fn blocks<W: World>() -> Vec<Case<W>> {
    vec![
        case::<sp::spdk_thread_lib_init, W>(None, |s| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { s.spdk_thread_lib_init(Some(made), 0) })
        }),
        case::<sp::spdk_thread_create, W>(Some(Got::Null(true)), |s| {
            // SAFETY: refused, so not made.
            Got::Null(unsafe { s.spdk_thread_create(c"refused".as_ptr(), null()) }.is_null())
        }),
        case::<sp::spdk_bdev_open_ext, W>(None, |s| {
            let (mut desc, mut ctx) = (never::<abi::spdk_bdev_desc>(), 7_u64);
            // SAFETY: refused, so not made.
            let got = unsafe {
                s.spdk_bdev_open_ext(
                    c"Malloc0".as_ptr(),
                    true,
                    told,
                    (&raw mut ctx).cast(),
                    &raw mut desc,
                )
            };
            assert!(desc == never() && ctx == 7, "nothing is written");
            Got::Int(got)
        }),
        case::<sp::spdk_bdev_get_io_channel, W>(Some(Got::Null(true)), |s| {
            // SAFETY: refused, so not made.
            Got::Null(unsafe { s.spdk_bdev_get_io_channel(never()) }.is_null())
        }),
        case::<sp::spdk_bdev_read_blocks, W>(None, |s| {
            let (mut block, mut arg) = ([0xff_u8; 512], 7_u64);
            let (buf, arg_at) = (block.as_mut_ptr().cast(), (&raw mut arg).cast());
            // SAFETY: refused, so not made.
            let got =
                unsafe { s.spdk_bdev_read_blocks(never(), never(), buf, 0, 1, finished, arg_at) };
            assert!(block.iter().all(|b| *b == 0xff) && arg == 7);
            Got::Int(got)
        }),
        case::<sp::spdk_bdev_write_blocks, W>(None, |s| {
            let (mut block, mut arg) = ([0xff_u8; 512], 7_u64);
            let (buf, arg_at) = (block.as_mut_ptr().cast(), (&raw mut arg).cast());
            // SAFETY: refused, so not made.
            let got =
                unsafe { s.spdk_bdev_write_blocks(never(), never(), buf, 0, 1, finished, arg_at) };
            assert!(block.iter().all(|b| *b == 0xff) && arg == 7);
            Got::Int(got)
        }),
        case::<sp::spdk_bdev_flush_blocks, W>(None, |s| {
            let mut arg = 7_u64;
            let arg_at = (&raw mut arg).cast();
            // SAFETY: refused, so not made.
            let got = unsafe { s.spdk_bdev_flush_blocks(never(), never(), 0, 1, finished, arg_at) };
            assert_eq!(arg, 7);
            Got::Int(got)
        }),
    ]
}

fn memory_domains<W: World>() -> Vec<Case<W>> {
    vec![case::<sp::spdk_memory_domain_create, W>(None, |s| {
        let mut domain = never::<abi::spdk_memory_domain>();
        let kind = abi::spdk_dma_device_type::TYPE_RDMA;
        // SAFETY: refused, so not made: `domain` is left as it was.
        let got =
            unsafe { s.spdk_memory_domain_create(&raw mut domain, kind, never(), c"x".as_ptr()) };
        assert_eq!(domain, never());
        Got::Int(got)
    })]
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
                assert!(
                    !case.codes.is_empty(),
                    "{}: a refusable entry lists a code",
                    case.entry
                );
                for code in case.codes {
                    let (entry, name) = (case.entry, code.0);
                    let watch = Watch::family("spdk");
                    watch.refuse(entry, name);
                    let w = observed! { observer: watch.clone() };
                    let Some(s) = spdk(&w) else { return };
                    let got = (case.call)(&s);
                    if name == "FAILED" {
                        let marker = case
                            .marker
                            .expect("the entry lists the failure with no reason");
                        assert_eq!(got, marker, "{entry} refused with no reason");
                    } else {
                        let number = code.1.get();
                        // Where a bare -1 is the failure with no reason, no code is 1.
                        assert!(
                            number != 1 || case.marker != Some(Got::Int(-1)),
                            "{entry}: no code is the bare -1"
                        );
                        assert_eq!(got, Got::Int(-number), "{entry} refused with {name}");
                    }
                    let seen = watch.of(entry);
                    assert_eq!(
                        (seen.entered, seen.refused, seen.succeeded, seen.failed),
                        (1, 1, 0, 0),
                        "{entry}: told once, refused, and the function itself never called"
                    );
                    // The version is pinned, so binding calls nothing either.
                    assert_eq!(watch.all().len(), 1, "{entry}: nothing else was called");
                    refusals += 1;
                }
            }
        };
    }
    walk!(env_layer());
    walk!(attaching());
    walk!(commands());
    walk!(blocks());
    walk!(memory_domains());
    assert_eq!(
        RAN.load(Ordering::Relaxed),
        0,
        "a refused call runs no callback"
    );
    assert_eq!(
        entries, 30,
        "every entry of the catalogue that lists a failure a test may ask for"
    );
    assert_eq!(refusals, 54, "each with every code it lists");
}

#[test]
fn what_undoes_a_step_or_only_reads_cannot_be_refused() {
    fn codes<C: LibraryCall>() -> usize {
        C::CODES.len()
    }
    // What frees, detaches, stops or unregisters: a test that refused it would leak what the
    // step made. Each row says `undoes: true`, which the catalogue refuses beside a code a
    // test may ask for.
    assert_eq!(codes::<sp::spdk_env_fini>(), 0);
    assert_eq!(codes::<sp::spdk_env_dpdk_post_fini>(), 0);
    assert_eq!(codes::<sp::spdk_free>(), 0);
    assert_eq!(codes::<sp::spdk_mem_unregister>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_detach>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_detach_async>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_detach_poll_async>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ctrlr_free_io_qpair>(), 0);
    // What fails only by misuse: no surroundings cause it.
    assert_eq!(codes::<sp::spdk_pci_addr_parse>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_transport_id_parse>(), 0);
    // What cannot fail.
    assert_eq!(codes::<sp::spdk_env_opts_init>(), 0);
    assert_eq!(codes::<sp::spdk_env_dpdk_external_init>(), 0);
    assert_eq!(codes::<sp::spdk_iommu_is_enabled>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ctrlr_get_default_ctrlr_opts>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ctrlr_get_data>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ctrlr_get_first_active_ns>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ctrlr_get_next_active_ns>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ns_get_id>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ns_get_sector_size>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ns_get_num_sectors>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ns_get_max_io_xfer_size>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ns_get_flags>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ns_get_data>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ctrlr_get_default_io_qpair_opts>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ctrlr_is_failed>(), 0);
    assert_eq!(
        codes::<sp::spdk_nvme_ctrlr_get_admin_qp_failure_reason>(),
        0
    );
    assert_eq!(codes::<sp::spdk_nvme_qpair_get_failure_reason>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ctrlr_register_timeout_callback>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_qpair_get_num_outstanding_reqs>(), 0);
    // The threads, the subsystems and the block devices: what ends a thing.
    assert_eq!(codes::<sp::spdk_thread_lib_fini>(), 0);
    assert_eq!(codes::<sp::spdk_thread_exit>(), 0);
    assert_eq!(codes::<sp::spdk_thread_destroy>(), 0);
    assert_eq!(codes::<sp::spdk_put_io_channel>(), 0);
    assert_eq!(codes::<sp::spdk_subsystem_fini>(), 0);
    assert_eq!(codes::<sp::spdk_bdev_close>(), 0);
    assert_eq!(codes::<sp::spdk_bdev_free_io>(), 0);
    // What fails only by misuse.
    assert_eq!(codes::<sp::spdk_bdev_queue_io_wait>(), 0);
    // What cannot fail, or answers through a callback.
    assert_eq!(codes::<sp::spdk_set_thread>(), 0);
    assert_eq!(codes::<sp::spdk_get_thread>(), 0);
    assert_eq!(codes::<sp::spdk_thread_poll>(), 0);
    assert_eq!(codes::<sp::spdk_thread_is_exited>(), 0);
    assert_eq!(codes::<sp::spdk_thread_send_msg>(), 0);
    assert_eq!(codes::<sp::spdk_subsystem_init>(), 0);
    assert_eq!(codes::<sp::spdk_subsystem_load_config>(), 0);
    assert_eq!(codes::<sp::spdk_rpc_set_state>(), 0);
    assert_eq!(codes::<sp::spdk_bdev_desc_get_bdev>(), 0);
    assert_eq!(codes::<sp::spdk_bdev_get_block_size>(), 0);
    assert_eq!(codes::<sp::spdk_bdev_get_num_blocks>(), 0);
    assert_eq!(codes::<sp::spdk_bdev_get_buf_align>(), 0);
    assert_eq!(codes::<sp::spdk_bdev_has_write_cache>(), 0);
    assert_eq!(codes::<sp::spdk_bdev_io_type_supported>(), 0);
    assert_eq!(codes::<sp::spdk_bdev_io_get_nvme_status>(), 0);
    // The hooks and the memory domains: a destroy, what fails only by misuse, and lookups.
    assert_eq!(codes::<sp::spdk_memory_domain_destroy>(), 0);
    // The controller memory buffer's unmap: an undo.
    assert_eq!(codes::<sp::spdk_nvme_ctrlr_unmap_cmb>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_ctrlr_get_memory_domains>(), 0);
    assert_eq!(codes::<sp::spdk_nvme_rdma_init_hooks>(), 0);
    assert_eq!(codes::<sp::spdk_memory_domain_get_dma_device_type>(), 0);
    assert_eq!(codes::<sp::spdk_memory_domain_get_dma_device_id>(), 0);
    assert_eq!(codes::<sp::spdk_memory_domain_get_context>(), 0);
    assert_eq!(codes::<sp::spdk_memory_domain_get_first>(), 0);
    assert_eq!(codes::<sp::spdk_memory_domain_get_next>(), 0);
    assert_eq!(codes::<sp::spdk_memory_domain_get_system_domain>(), 0);
    assert_eq!(codes::<sp::spdk_memory_domain_set_translation>(), 0);
    assert_eq!(codes::<sp::spdk_memory_domain_translate_data>(), 0);
    // The pair's queue identifier: a read.
    assert_eq!(codes::<sp::spdk_nvme_qpair_get_id>(), 0);
    // 30 refusable and these 65 are the catalogue's 95 calls.
    assert_eq!(sp::Spdk::ENTRIES.len(), 95);
}

/// A call that hands the caller something to give back can never be made and then reported
/// as failed: its row must say so, and nothing else stops an observer from asking for that.
#[test]
fn every_row_that_makes_a_handle_moves_ownership() {
    // What a function of this library returns when it has made something. A namespace is
    // the controller's, the two identify answers are the driver's copies and a bdev is its
    // descriptor's: not made. Nor is the thread `spdk_get_thread` answers.
    const MADE: &[&str] = &[
        "*mut c_void",
        "*mut spdk_nvme_ctrlr",
        "*mut spdk_nvme_qpair",
        "*mut spdk_thread",
        "*mut spdk_io_channel",
    ];
    let makes = |row: &&devlib::abi::Prototype| {
        MADE.contains(&row.returned) && row.name != "spdk_get_thread"
    };
    let makers: Vec<_> = sp::Spdk::PROTOTYPES.iter().filter(makes).collect();
    for row in &makers {
        assert!(
            row.moves_ownership,
            "{} makes a handle: were it made and then reported as failed, the caller would \
             leak it, so its row says `moves_ownership: true`",
            row.name
        );
    }
    assert_eq!(
        makers.len(),
        6,
        "the allocation, the connect, the pair, the thread, the channel and the buffer's map"
    );
    let undo = sp::Spdk::PROTOTYPES.iter().filter(|row| row.undoes);
    assert_eq!(undo.count(), 17, "the rows that undo a step");
}
