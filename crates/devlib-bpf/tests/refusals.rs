//! Every call of the family a test can refuse, refused with each failure its entry lists: the
//! caller gets the answer the entry documents (a negated code, or a null pointer with the
//! code in `errno`), the arguments are left as they were, a callback given to the call never
//! runs, and libbpf itself is never called.
//!
//! The library is the installed one, loaded and resolved; no object is opened, since no call
//! reaches it. Where libbpf is absent, the test says so and passes.

mod common;

use core::ffi::{c_int, c_void};
use core::ptr::null;
use core::sync::atomic::{AtomicU32, Ordering};

use common::{Bound, bpf, errno, never};
use devlib::test_util::Watch;
use devlib_bpf::{self as lb, abi};
use worldports::{LibraryCall, World};
use worldports_host::observed;

/// What a refused call answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Got {
    /// A negated code.
    Int(c_int),
    /// A null pointer, and what `errno` held after it.
    Null(c_int),
    /// A pointer that is not null.
    Made,
}

struct Case<W: World> {
    entry: &'static str,
    codes: &'static [worldports::Code],
    call: fn(&Bound<W>) -> Got,
}

fn case<C: LibraryCall, W: World>(call: fn(&Bound<W>) -> Got) -> Case<W> {
    Case {
        entry: C::ENTRY,
        codes: C::CODES,
        call,
    }
}

fn pointer<T>(answer: *mut T) -> Got {
    if answer.is_null() {
        Got::Null(errno())
    } else {
        Got::Made
    }
}

/// How often a callback given to a refused call ran: never.
static RAN: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" fn sampled(_: *mut c_void, _: *mut c_void, _: usize) -> c_int {
    RAN.fetch_add(1, Ordering::Relaxed);
    0
}

// Every call below is refused before libbpf is reached: no argument is read, and none of the
// things the C functions need (an object, a map, a program, a reader) exists.

fn cases<W: World>() -> Vec<Case<W>> {
    vec![
        case::<lb::bpf_object__open_mem, W>(|b| {
            let bytes = [0x7f_u8; 4];
            // SAFETY: refused, so not made.
            pointer(unsafe { b.bpf_object__open_mem(bytes.as_ptr().cast(), 4, null()) })
        }),
        case::<lb::bpf_object__load, W>(|b| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { b.bpf_object__load(never()) })
        }),
        case::<lb::bpf_map__update_elem, W>(|b| {
            let (key, value) = (7_u32.to_ne_bytes(), 9_u64.to_ne_bytes());
            // SAFETY: refused, so not made.
            Got::Int(unsafe {
                b.bpf_map__update_elem(
                    never(),
                    key.as_ptr().cast(),
                    4,
                    value.as_ptr().cast(),
                    8,
                    abi::BPF_ANY,
                )
            })
        }),
        case::<lb::bpf_map__lookup_elem, W>(|b| {
            let (key, mut value) = (7_u32.to_ne_bytes(), [0x5a_u8; 8]);
            // SAFETY: refused, so not made.
            let got = unsafe {
                b.bpf_map__lookup_elem(
                    never(),
                    key.as_ptr().cast(),
                    4,
                    value.as_mut_ptr().cast(),
                    8,
                    0,
                )
            };
            assert_eq!(value, [0x5a; 8], "a refused read stores nothing");
            Got::Int(got)
        }),
        case::<lb::bpf_map__delete_elem, W>(|b| {
            let key = 7_u32.to_ne_bytes();
            // SAFETY: refused, so not made.
            Got::Int(unsafe { b.bpf_map__delete_elem(never(), key.as_ptr().cast(), 4, 0) })
        }),
        case::<lb::bpf_program__attach_xdp, W>(|b| {
            // SAFETY: refused, so not made.
            pointer(unsafe { b.bpf_program__attach_xdp(never(), 1) })
        }),
        case::<lb::bpf_xdp_query, W>(|b| {
            let mut opts = abi::bpf_xdp_query_opts::sized();
            opts.prog_id = 0x5a;
            // SAFETY: refused, so not made.
            let got = unsafe { b.bpf_xdp_query(1, 0, &raw mut opts) };
            assert_eq!(
                (opts.prog_id, opts.sz),
                (0x5a, 48),
                "a refused query stores nothing"
            );
            Got::Int(got)
        }),
        case::<lb::ring_buffer__new, W>(|b| {
            let mut ctx = 7_u64;
            // SAFETY: refused, so not made.
            let got = unsafe { b.ring_buffer__new(3, sampled, (&raw mut ctx).cast(), null()) };
            assert_eq!(ctx, 7);
            pointer(got)
        }),
        case::<lb::ring_buffer__poll, W>(|b| {
            // SAFETY: refused, so not made.
            Got::Int(unsafe { b.ring_buffer__poll(never(), 0) })
        }),
    ]
}

#[test]
fn each_refusable_call_refused_gives_its_documented_answer_and_changes_nothing_else() {
    let mut entries = 0;
    let mut refusals = 0;
    for case in cases() {
        entries += 1;
        assert!(
            !case.codes.is_empty(),
            "{}: a refusable entry lists a code",
            case.entry
        );
        for code in case.codes {
            let (entry, name, number) = (case.entry, code.0, code.1.get());
            let watch = Watch::family("bpf");
            let w = observed! { observer: watch.clone() };
            let Some(b) = bpf(&w) else { return };
            // Binding read the library's release through its two functions, and nothing else.
            watch.reset();
            watch.refuse(entry, name);
            let got = (case.call)(&b);
            assert!(
                got == Got::Int(-number) || got == Got::Null(number),
                "{entry} refused with {name}: {got:?}"
            );
            let seen = watch.of(entry);
            assert_eq!(
                (seen.entered, seen.refused, seen.succeeded, seen.failed),
                (1, 1, 0, 0),
                "{entry}: told once, refused, and the function itself never called"
            );
            assert_eq!(watch.all().len(), 1, "{entry}: nothing else was called");
            refusals += 1;
        }
    }
    assert_eq!(
        RAN.load(Ordering::Relaxed),
        0,
        "a refused call runs no callback"
    );
    assert_eq!(
        entries, 9,
        "every entry of the catalogue that lists a failure a test may ask for"
    );
    assert_eq!(refusals, 23, "each with every code it lists");
}

#[test]
fn what_undoes_a_step_or_only_reads_cannot_be_refused() {
    fn codes<C: LibraryCall>() -> usize {
        C::CODES.len()
    }
    // What closes, detaches or frees: a test that refused it would leak what the step made.
    assert_eq!(codes::<lb::bpf_object__close>(), 0);
    assert_eq!(codes::<lb::bpf_link__destroy>(), 0);
    assert_eq!(codes::<lb::ring_buffer__free>(), 0);
    // What fails only by misuse: no surroundings cause it.
    assert_eq!(codes::<lb::bpf_object__find_program_by_name>(), 0);
    assert_eq!(codes::<lb::bpf_object__find_map_by_name>(), 0);
    assert_eq!(codes::<lb::bpf_map__set_max_entries>(), 0);
    assert_eq!(codes::<lb::bpf_map__fd>(), 0);
    // What cannot fail.
    assert_eq!(codes::<lb::libbpf_set_print>(), 0);
    assert_eq!(codes::<lb::bpf_map__type>(), 0);
    assert_eq!(codes::<lb::bpf_map__key_size>(), 0);
    assert_eq!(codes::<lb::bpf_map__value_size>(), 0);
    assert_eq!(codes::<lb::bpf_map__max_entries>(), 0);
    assert_eq!(codes::<lb::bpf_map__map_flags>(), 0);
    assert_eq!(codes::<lb::bpf_map__initial_value>(), 0);
    // What answers only what its callback answered.
    assert_eq!(codes::<lb::ring_buffer__consume>(), 0);
    // The 9 refusable and these 15 are the catalogue's 24 calls.
    assert_eq!(lb::Bpf::ENTRIES.len(), 24);
}

/// A call that hands the caller something to give back can never be made and then reported
/// as failed: its row must say so, and nothing else stops an observer from asking for that.
#[test]
fn every_row_that_makes_a_handle_moves_ownership() {
    // What a function of this library returns when it has made something.
    const MADE: &[&str] = &["*mut bpf_object", "*mut bpf_link", "*mut ring_buffer"];
    let rows = lb::Bpf::PROTOTYPES;
    let makers: Vec<_> = rows
        .iter()
        .filter(|row| MADE.contains(&row.returned))
        .collect();
    for row in &makers {
        assert!(
            row.moves_ownership,
            "{} makes a handle: were it made and then reported as failed, the caller would \
             leak it, so its row says `moves_ownership: true`",
            row.name
        );
    }
    assert_eq!(makers.len(), 3, "the rows that make a handle");
    assert_eq!(
        rows.iter().filter(|row| row.undoes).count(),
        3,
        "the rows that undo a step"
    );
}
