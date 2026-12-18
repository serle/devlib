//! Every entry a test may refuse, refused with each of its codes: the function is not called,
//! the answer is the one the entry documents, in the place it documents (a null pointer or -1
//! with the code in `errno`, or the code returned), and each out argument holds what the real
//! function leaves after that failure.
//!
//! No device is opened and no entry is ever called: a refused call does not reach the library.
//! The slots are read from a context made here, of plain memory, whose functions are never
//! reached. Where the library is absent, the test says so and passes.

use core::ffi::{c_int, c_void};
use std::io;

use devlib::LoadError;
use devlib::test_util::{Seen, Watch, absent};
use devlib_ibverbs::abi;
use worldports::{Call, LibraryCall, World};
use worldports_host::observed;

/// Every entry of the catalogue that lists a failure a test may ask for.
#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:refusals" = devlib::Version::node("IBVERBS_1.12")))]
struct Refusable {
    ibv_get_device_list: _,
    ibv_open_device: _,
    ibv_query_device: _,
    ibv_query_gid: _,
    ibv_alloc_pd: _,
    ibv_reg_mr: _,
    ibv_reg_mr_iova2: _,
    ibv_reg_dmabuf_mr: _,
    ibv_dereg_mr: _,
    ibv_query_port: _,
    ibv_query_pkey: _,
    ibv_get_pkey_index: _,
    _ibv_query_gid_ex: _,
    ibv_fork_init: _,
    ibv_get_async_event: _,
    ibv_create_comp_channel: _,
    ibv_destroy_comp_channel: _,
    ibv_create_cq: _,
    ibv_resize_cq: _,
    ibv_destroy_cq: _,
    ibv_get_cq_event: _,
    ibv_create_srq: _,
    ibv_modify_srq: _,
    ibv_query_srq: _,
    ibv_destroy_srq: _,
    ibv_create_qp: _,
    ibv_modify_qp: _,
    ibv_query_qp: _,
    ibv_destroy_qp: _,
    ibv_create_ah: _,
}

/// Every slot of the catalogue, and what its one call needs: all of them refusable.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
struct Slots {
    post_send: _,
    post_recv: _,
    post_srq_recv: _,
    poll_cq: _,
    req_notify_cq: _,
    query_port: _,
    query_device_ex: _,
    advise_mr: _,
    alloc_mw: _,
    dealloc_mw: _,
    ibv_query_port: _,
}

/// A provider's functions for a context of plain memory: a refused call reaches none.
mod never {
    use core::ffi::c_int;

    use devlib_ibverbs::abi;

    pub unsafe extern "C" fn post_send(
        _: *mut abi::ibv_qp,
        _: *mut abi::ibv_send_wr,
        _: *mut *mut abi::ibv_send_wr,
    ) -> c_int {
        unreachable!("a refused call does not reach the provider")
    }

    pub unsafe extern "C" fn post_recv(
        _: *mut abi::ibv_qp,
        _: *mut abi::ibv_recv_wr,
        _: *mut *mut abi::ibv_recv_wr,
    ) -> c_int {
        unreachable!("a refused call does not reach the provider")
    }

    pub unsafe extern "C" fn post_srq_recv(
        _: *mut abi::ibv_srq,
        _: *mut abi::ibv_recv_wr,
        _: *mut *mut abi::ibv_recv_wr,
    ) -> c_int {
        unreachable!("a refused call does not reach the provider")
    }

    pub unsafe extern "C" fn poll_cq(_: *mut abi::ibv_cq, _: c_int, _: *mut abi::ibv_wc) -> c_int {
        unreachable!("a refused call does not reach the provider")
    }

    pub unsafe extern "C" fn req_notify_cq(_: *mut abi::ibv_cq, _: c_int) -> c_int {
        unreachable!("a refused call does not reach the provider")
    }

    pub unsafe extern "C" fn query_port(
        _: *mut abi::ibv_context,
        _: u8,
        _: *mut abi::ibv_port_attr,
        _: usize,
    ) -> c_int {
        unreachable!("a refused call does not reach the provider")
    }

    pub unsafe extern "C" fn query_device_ex(
        _: *mut abi::ibv_context,
        _: *const abi::ibv_query_device_ex_input,
        _: *mut abi::ibv_device_attr_ex,
        _: usize,
    ) -> c_int {
        unreachable!("a refused call does not reach the provider")
    }

    pub unsafe extern "C" fn alloc_mw(
        _: *mut abi::ibv_pd,
        _: abi::ibv_mw_type,
    ) -> *mut abi::ibv_mw {
        unreachable!("a refused call does not reach the provider")
    }

    pub unsafe extern "C" fn dealloc_mw(_: *mut abi::ibv_mw) -> c_int {
        unreachable!("an undo is not refused, and this test makes none")
    }

    pub unsafe extern "C" fn advise_mr(
        _: *mut abi::ibv_pd,
        _: abi::ibv_advise_mr_advice,
        _: u32,
        _: *mut abi::ibv_sge,
        _: u32,
    ) -> c_int {
        unreachable!("a refused call does not reach the provider")
    }
}

/// An open device as a current provider lays one out, made of plain memory: the structure
/// the context ends, whole, with every slot of the catalogue filled.
fn context() -> Box<abi::verbs_context> {
    let mut whole = Box::<abi::verbs_context>::default();
    whole.sz = size_of::<abi::verbs_context>();
    whole.query_port = Some(never::query_port);
    whole.query_device_ex = Some(never::query_device_ex);
    whole.advise_mr = Some(never::advise_mr);
    whole.context.abi_compat = core::ptr::without_provenance_mut(usize::MAX);
    whole.context.ops.post_send = Some(never::post_send);
    whole.context.ops.post_recv = Some(never::post_recv);
    whole.context.ops.post_srq_recv = Some(never::post_srq_recv);
    whole.context.ops.poll_cq = Some(never::poll_cq);
    whole.context.ops.req_notify_cq = Some(never::req_notify_cq);
    whole.context.ops.alloc_mw = Some(never::alloc_mw);
    whole.context.ops.dealloc_mw = Some(never::dealloc_mw);
    whole
}

/// An address no call is ever given a chance to read.
fn untouched<T>() -> *mut T {
    core::ptr::without_provenance_mut(0x5a5a_5a5a_5a5a_5a50)
}

/// The calling thread's `errno`.
fn errno() -> Option<i32> {
    io::Error::last_os_error().raw_os_error()
}

/// A null pointer, with the code in `errno`.
fn null_with_errno<T>(answer: *mut T, code: i32) -> bool {
    answer.is_null() && errno() == Some(code)
}

/// The code itself.
fn returned(answer: c_int, code: i32) -> bool {
    answer == code
}

/// -1 and no reason: the failure `FAILED`, whose number nothing answers.
fn minus_one(answer: c_int, _: i32) -> bool {
    answer == -1
}

/// Refuses `$entry` with each of its codes in turn, calling it with `$arg`s each time, and
/// checks that the function was never called, that `$failed` holds of the answer and the
/// code's number, and `$left` afterwards. Answers how many codes that was.
macro_rules! refused {
    ($verbs:ident, $watch:ident, $entry:ident($($arg:expr),*), $failed:expr, $left:expr) => {{
        let entry = <devlib_ibverbs::$entry as Call>::ENTRY;
        let codes = <devlib_ibverbs::$entry as LibraryCall>::CODES;
        assert!(!codes.is_empty(), "{entry} lists a failure to ask for");
        for (name, number) in codes {
            $watch.reset();
            $watch.refuse(entry, name);
            // SAFETY: the observer refuses this call, so the function is never called and no
            // argument is read; the one store a refusal makes is through a live local.
            let answer = unsafe { $verbs.$entry($($arg),*) };
            let failed: fn(_, i32) -> bool = $failed;
            assert!(failed(answer, number.get()), "{entry} refused with {name}");
            assert_eq!(
                $watch.of(entry),
                Seen::REFUSED,
                "{entry}: told once, refused, and the function itself never called"
            );
            assert_eq!($watch.all().len(), 1, "{entry}: nothing else was called");
            assert!($left, "{entry} refused with {name}: what its out argument was left as");
        }
        codes.len()
    }};
}

#[test]
fn every_refusable_entry_refused_answers_its_code_and_leaves_what_the_function_leaves() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let verbs = match Refusable::resolve(&w) {
        Ok(verbs) => verbs,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libibverbs.so.1 is not installed");
        }
        Err(LoadError::DriverTooOld { .. }) => {
            return absent("the library is older than IBVERBS_1.12, the newest refusable entry");
        }
        Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
    };
    // A node library has no version function: binding called nothing of the family.
    assert!(watch.all().is_empty(), "{:?}", watch.all());
    let mut refusals = 0;

    // A failed listing stores no devices.
    let mut devices: c_int = 77;
    refusals += refused!(
        verbs,
        watch,
        ibv_get_device_list(&raw mut devices),
        null_with_errno,
        {
            let left = devices == 0;
            devices = 77;
            left
        }
    );
    refusals += refused!(
        verbs,
        watch,
        ibv_open_device(untouched()),
        null_with_errno,
        true
    );

    // The two queries copy nothing out when the command fails.
    let mut attr = abi::ibv_device_attr::default();
    refusals += refused!(
        verbs,
        watch,
        ibv_query_device(untouched(), &raw mut attr),
        returned,
        attr.phys_port_cnt == 0 && attr.max_mr == 0
    );
    let mut gid = abi::ibv_gid { raw: [0x5a; 16] };
    refusals += refused!(
        verbs,
        watch,
        ibv_query_gid(untouched(), 1, 0, &raw mut gid),
        minus_one,
        // SAFETY: every bit pattern is 16 bytes.
        unsafe { gid.raw } == [0x5a; 16]
    );

    refusals += refused!(
        verbs,
        watch,
        ibv_alloc_pd(untouched()),
        null_with_errno,
        true
    );

    // The three registrations: the memory is not read, pinned or written.
    let mut page = [0x5a_u8; 64];
    let addr = page.as_mut_ptr().cast::<c_void>();
    refusals += refused!(
        verbs,
        watch,
        ibv_reg_mr(untouched(), addr, page.len(), 0),
        null_with_errno,
        page == [0x5a; 64]
    );
    refusals += refused!(
        verbs,
        watch,
        ibv_reg_mr_iova2(untouched(), addr, page.len(), 0, 0),
        null_with_errno,
        page == [0x5a; 64]
    );
    refusals += refused!(
        verbs,
        watch,
        ibv_reg_dmabuf_mr(untouched(), 0, 4096, 0, -1, 0),
        null_with_errno,
        true
    );

    // A deregistration asked for by name answers its code and keeps the region.
    refusals += refused!(verbs, watch, ibv_dereg_mr(untouched()), returned, true);

    assert_eq!(
        refusals, 17,
        "the nine entries of a registration, 17 codes between them"
    );
    refusals += the_queries(&verbs, &watch);
    refusals += the_queues(&verbs, &watch);
    assert_eq!(
        refusals, 52,
        "30 entries found by name, 52 codes between them"
    );
    // A refused call is still shown to the observer with its arguments, and none was labelled.
    let lines = watch.lines();
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("ibverbs.ibv_reg_dmabuf_mr ") && l.contains("fd=-1")),
        "{lines:?}"
    );
    assert!(watch.sites().is_empty());
}

type Bound<W> = devlib_ibverbs::Bound<W, &'static Refusable>;

/// The port and device queries, the fork switch and the event reader: 9 codes.
fn the_queries<W: World>(verbs: &Bound<W>, watch: &Watch) -> usize {
    let mut refusals = 0;
    let mut port = abi::ibv_port_attr {
        lid: 0x5a5a,
        ..Default::default()
    };
    refusals += refused!(
        verbs,
        watch,
        ibv_query_port(untouched(), 1, (&raw mut port).cast()),
        returned,
        port.lid == 0x5a5a && port.gid_tbl_len == 0
    );
    let mut pkey: abi::__be16 = 0x5a5a;
    refusals += refused!(
        verbs,
        watch,
        ibv_query_pkey(untouched(), 1, 0, &raw mut pkey),
        minus_one,
        pkey == 0x5a5a
    );
    refusals += refused!(
        verbs,
        watch,
        ibv_get_pkey_index(untouched(), 1, 0xffff),
        minus_one,
        true
    );
    let mut entry = abi::ibv_gid_entry {
        port_num: 0x5a,
        ..Default::default()
    };
    let size = size_of::<abi::ibv_gid_entry>();
    refusals += refused!(
        verbs,
        watch,
        _ibv_query_gid_ex(untouched(), 1, 0, &raw mut entry, 0, size),
        returned,
        entry.port_num == 0x5a && entry.gid_index == 0
    );
    refusals += refused!(verbs, watch, ibv_fork_init(), returned, true);
    let mut event = abi::ibv_async_event {
        event_type: abi::ibv_event_type(0x5a),
        ..Default::default()
    };
    refusals += refused!(
        verbs,
        watch,
        ibv_get_async_event(untouched(), &raw mut event),
        minus_one,
        event.event_type.0 == 0x5a
    );
    refusals
}

/// Completion channels and queues, shared receive queues, queue pairs and address handles:
/// 26 codes. A destroy asked for by name answers its code and keeps the object.
fn the_queues<W: World>(verbs: &Bound<W>, watch: &Watch) -> usize {
    let mut refusals = 0;
    refusals += refused!(
        verbs,
        watch,
        ibv_create_comp_channel(untouched()),
        null_with_errno,
        true
    );
    refusals += refused!(
        verbs,
        watch,
        ibv_destroy_comp_channel(untouched()),
        returned,
        true
    );
    refusals += refused!(
        verbs,
        watch,
        ibv_create_cq(untouched(), 16, untouched(), untouched(), 0),
        null_with_errno,
        true
    );
    refusals += refused!(verbs, watch, ibv_resize_cq(untouched(), 64), returned, true);
    refusals += refused!(verbs, watch, ibv_destroy_cq(untouched()), returned, true);
    let (mut cq, mut word) = (untouched::<abi::ibv_cq>(), untouched::<c_void>());
    refusals += refused!(
        verbs,
        watch,
        ibv_get_cq_event(untouched(), &raw mut cq, &raw mut word),
        minus_one,
        cq == untouched() && word == untouched()
    );

    // A failed create grants nothing: the attributes are as the caller wrote them.
    let asked = abi::ibv_srq_attr {
        max_wr: 16,
        max_sge: 1,
        srq_limit: 0,
    };
    let mut init = abi::ibv_srq_init_attr {
        srq_context: untouched(),
        attr: asked,
    };
    refusals += refused!(
        verbs,
        watch,
        ibv_create_srq(untouched(), &raw mut init),
        null_with_errno,
        init.attr.max_wr == 16 && init.attr.max_sge == 1
    );
    let mut attr = abi::ibv_srq_attr {
        srq_limit: 0x5a,
        ..asked
    };
    refusals += refused!(
        verbs,
        watch,
        ibv_modify_srq(untouched(), &raw mut attr, 2),
        returned,
        attr.srq_limit == 0x5a
    );
    refusals += refused!(
        verbs,
        watch,
        ibv_query_srq(untouched(), &raw mut attr),
        returned,
        attr.srq_limit == 0x5a && attr.max_wr == 16
    );
    refusals += refused!(verbs, watch, ibv_destroy_srq(untouched()), returned, true);

    let mut init = abi::ibv_qp_init_attr::default();
    init.cap.max_send_wr = 0x5a;
    refusals += refused!(
        verbs,
        watch,
        ibv_create_qp(untouched(), &raw mut init),
        null_with_errno,
        init.cap.max_send_wr == 0x5a && init.cap.max_recv_wr == 0
    );
    let mut attr = abi::ibv_qp_attr {
        qkey: 0x5a,
        ..Default::default()
    };
    refusals += refused!(
        verbs,
        watch,
        ibv_modify_qp(untouched(), &raw mut attr, 1),
        returned,
        attr.qkey == 0x5a
    );
    refusals += refused!(
        verbs,
        watch,
        ibv_query_qp(untouched(), &raw mut attr, 1, &raw mut init),
        returned,
        attr.qkey == 0x5a && attr.qp_state.0 == 0 && init.cap.max_send_wr == 0x5a
    );
    refusals += refused!(verbs, watch, ibv_destroy_qp(untouched()), returned, true);
    let mut path = abi::ibv_ah_attr {
        dlid: 0x5a,
        ..Default::default()
    };
    refusals += refused!(
        verbs,
        watch,
        ibv_create_ah(untouched(), &raw mut path),
        null_with_errno,
        path.dlid == 0x5a
    );
    refusals
}

#[test]
fn every_slot_refused_answers_its_code_and_reaches_no_provider() {
    let watch = Watch::family("ibverbs");
    let w = observed! { observer: watch.clone() };
    let verbs = match Refusable::resolve(&w) {
        Ok(verbs) => verbs,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return absent("libibverbs.so.1 is not installed");
        }
        Err(LoadError::DriverTooOld { .. }) => {
            return absent("the library is older than IBVERBS_1.12, the newest refusable entry");
        }
        Err(other) => panic!("libibverbs is installed and did not resolve: {other}"),
    };
    let mut whole = context();
    let context = &raw mut whole.context;
    // SAFETY: the context is laid out as the library lays one out, and outlives the table.
    let ops = unsafe { verbs.resolve_for::<Slots>(context) }.expect("every slot is filled");
    assert!(
        watch.all().is_empty(),
        "reading a table calls nothing: {:?}",
        watch.all()
    );
    let mut refusals = 0;

    // A refused post names the chain's first request as the one not posted.
    let mut send = abi::ibv_send_wr {
        wr_id: 1,
        ..Default::default()
    };
    let mut bad = untouched::<abi::ibv_send_wr>();
    refusals += refused!(
        ops,
        watch,
        post_send(untouched(), &raw mut send, &raw mut bad),
        returned,
        {
            let left = bad == &raw mut send;
            bad = untouched();
            left
        }
    );
    let mut recv = abi::ibv_recv_wr {
        wr_id: 2,
        ..Default::default()
    };
    let mut bad = untouched::<abi::ibv_recv_wr>();
    refusals += refused!(
        ops,
        watch,
        post_recv(untouched(), &raw mut recv, &raw mut bad),
        returned,
        {
            let left = bad == &raw mut recv;
            bad = untouched();
            left
        }
    );
    refusals += refused!(
        ops,
        watch,
        post_srq_recv(untouched(), &raw mut recv, &raw mut bad),
        returned,
        {
            let left = bad == &raw mut recv;
            bad = untouched();
            left
        }
    );
    // A poll that fails with no reason answers a bare -1, and stores no completion.
    let mut wc = abi::ibv_wc {
        wr_id: 0x5a,
        ..Default::default()
    };
    refusals += refused!(
        ops,
        watch,
        poll_cq(untouched(), 1, &raw mut wc),
        minus_one,
        wc.wr_id == 0x5a
    );
    refusals += refused!(ops, watch, req_notify_cq(untouched(), 0), returned, true);
    let mut port = abi::ibv_port_attr {
        lid: 0x5a5a,
        ..Default::default()
    };
    let len = size_of::<abi::ibv_port_attr>();
    refusals += refused!(
        ops,
        watch,
        query_port(context, 1, &raw mut port, len),
        returned,
        port.lid == 0x5a5a
    );
    // The header's port query refused: neither way is tried, and nothing is zeroed.
    refusals += refused!(
        ops,
        watch,
        port_attr(context, 1, &raw mut port),
        returned,
        port.lid == 0x5a5a
    );
    // Asked of a device, and advice on a region: neither reaches the provider.
    let mut attr = abi::ibv_device_attr_ex {
        comp_mask: 0x5a,
        ..Default::default()
    };
    let size = size_of::<abi::ibv_device_attr_ex>();
    refusals += refused!(
        ops,
        watch,
        query_device_ex(context, core::ptr::null(), &raw mut attr, size),
        returned,
        attr.comp_mask == 0x5a
    );
    refusals += refused!(
        ops,
        watch,
        advise_mr(
            untouched(),
            abi::ibv_advise_mr_advice::PREFETCH,
            0,
            untouched(),
            1
        ),
        returned,
        true
    );
    // A window the provider will not allocate: null, with the reason in `errno`.
    refusals += refused!(
        ops,
        watch,
        alloc_mw(untouched(), abi::ibv_mw_type::TYPE_2),
        null_with_errno,
        true
    );
    assert_eq!(
        refusals, 10,
        "the nine refusable slots and the one call, a code each"
    );
    drop(whole);
}

#[test]
fn what_undoes_a_step_or_only_reads_cannot_be_refused() {
    fn codes<C: LibraryCall>() -> usize {
        C::CODES.len()
    }
    assert_eq!(codes::<devlib_ibverbs::ibv_free_device_list>(), 0);
    assert_eq!(codes::<devlib_ibverbs::ibv_get_device_name>(), 0);
    assert_eq!(codes::<devlib_ibverbs::ibv_get_device_guid>(), 0);
    assert_eq!(codes::<devlib_ibverbs::ibv_close_device>(), 0);
    assert_eq!(codes::<devlib_ibverbs::ibv_dealloc_pd>(), 0);
    assert_eq!(codes::<devlib_ibverbs::ibv_is_fork_initialized>(), 0);
    assert_eq!(codes::<devlib_ibverbs::ibv_ack_async_event>(), 0);
    assert_eq!(codes::<devlib_ibverbs::ibv_ack_cq_events>(), 0);
    assert_eq!(codes::<devlib_ibverbs::ibv_destroy_ah>(), 0);
    assert_eq!(codes::<devlib_ibverbs::dealloc_mw>(), 0);
    assert_eq!(codes::<devlib_ibverbs::free_dm>(), 0);
    // A destroy lists only the failure seen to leave the object in place.
    assert_eq!(codes::<devlib_ibverbs::ibv_destroy_cq>(), 1);
    // The 30 entries and 9 slots refused above, the four device-memory slots (refusable, and
    // refused on the hardware's own test), and these eleven are the whole catalogue.
    assert_eq!(devlib_ibverbs::Ibverbs::ENTRIES.len(), 54);
}

/// A call that hands the caller something to give back can never be made and then reported
/// as failed: its row must say so, and nothing else stops an observer from asking for that.
#[test]
fn every_row_that_makes_a_handle_moves_ownership() {
    // What a function of this library returns when it has made something.
    const MADE: &[&str] = &[
        "*mut *mut ibv_device",
        "*mut ibv_context",
        "*mut ibv_pd",
        "*mut ibv_mr",
        "*mut ibv_comp_channel",
        "*mut ibv_cq",
        "*mut ibv_srq",
        "*mut ibv_qp",
        "*mut ibv_ah",
        "*mut ibv_mw",
        "*mut ibv_dm",
    ];
    let makes = |row: &&devlib::abi::Prototype| MADE.contains(&row.returned);
    let makers: Vec<_> = devlib_ibverbs::Ibverbs::PROTOTYPES
        .iter()
        .filter(makes)
        .collect();
    for row in &makers {
        assert!(
            row.moves_ownership,
            "{} makes a handle: were it made and then reported as failed, the caller would \
             leak it, so its row says `moves_ownership: true`",
            row.name
        );
    }
    assert_eq!(makers.len(), 14, "the rows that make a handle");
    let undo = devlib_ibverbs::Ibverbs::PROTOTYPES
        .iter()
        .filter(|row| row.undoes);
    assert_eq!(undo.count(), 11, "the rows that undo a step");
}
