//! A map's memory shared with the process: an array declared `BPF_F_MMAPABLE`, mapped from its
//! descriptor, and an arena, libbpf's mapping; both read and written only by atomics, and both
//! kept by a count of their object.
//!
//! Creating a map needs the right to load (`CAP_BPF`), so the test runs where
//! `DEVLIB_XDP_IF` is set, and otherwise runs itself again under `DEVLIB_XDP_RUN`, as
//! `steer.rs` does; with neither, it says it is skipped. The refusal of an arena whose missing
//! pages fault loads no program, so it needs `CAP_BPF` alone and no interface.

mod common;

use core::sync::atomic::{AtomicU64, Ordering};

use common::{FAULTS, SHARED, bpf, pair};
use devlib::test_util::{Seen, Watch};
use devlib_bpf::{MapError, Object, ObjectSpec, abi};
use worldports_host::observed;

/// Reaches the `u64` at `index` of the range, as an atomic.
fn word(memory: &devlib_bpf::MapMemory<impl worldports::World>, index: usize) -> &AtomicU64 {
    assert!((index + 1) * 8 <= memory.len());
    let at = memory.as_ptr().as_ptr().wrapping_add(index * 8);
    assert!(at.addr().is_multiple_of(8), "a page-aligned range");
    #[expect(clippy::cast_ptr_alignment, reason = "the alignment is checked above")]
    let at = at.cast::<u64>();
    // SAFETY: the range is mapped while `memory` lives, the address is aligned (checked), and
    // every access to it (the kernel's and this test's) is atomic.
    unsafe { AtomicU64::from_ptr(at) }
}

#[test]
fn a_map_s_memory_is_shared_atomically_and_outlives_its_object_handle() {
    if pair("a_map_s_memory_is_shared_atomically_and_outlives_its_object_handle").is_none() {
        return;
    }
    let watch = Watch::family("bpf");
    let w = observed! { observer: watch.clone() };
    let b = bpf(&w).expect("libbpf, where the run was given the right");
    let spec = ObjectSpec {
        bytes: SHARED,
        name: Some(c"shared"),
        sizes: &[],
        log: None,
    };
    // SAFETY: a committed fixture.
    let object = unsafe { Object::new(&b, spec) }.expect("the fixture loads");

    // The mappable array: 16 eight-byte values, one page.
    let stats = object
        .map_memory(&b, c"stats")
        .expect("a mappable array maps");
    assert_eq!(stats.len(), 4096);
    assert_eq!(stats.object_counts(), 2);
    let map = object.map(&b, c"stats").expect("the map");
    // A store through the mapping is what the kernel reads...
    word(&stats, 1).store(0x5a5a, Ordering::Relaxed);
    let mut value = [0; 8];
    assert!(
        map.lookup(&b, &1_u32.to_ne_bytes(), &mut value)
            .expect("a read")
    );
    assert_eq!(u64::from_ne_bytes(value), 0x5a5a);
    // ...and the kernel's write is what the mapping reads.
    map.update(&b, &2_u32.to_ne_bytes(), &7_u64.to_ne_bytes(), abi::BPF_ANY)
        .expect("a write");
    assert_eq!(word(&stats, 2).load(Ordering::Relaxed), 7);

    // Neither another kind nor an array not declared mappable is mapped.
    match object.map_memory(&b, c"plain") {
        Err(MapError::NotMappable { kind, flags }) => {
            assert_eq!(
                (kind, flags & devlib_bpf::BPF_F_MMAPABLE),
                (abi::bpf_map_type::ARRAY, 0)
            );
        }
        other => panic!("an array not declared mappable: {other:?}"),
    }
    let missing = object.map_memory(&b, c"absent").expect_err("no such map");
    assert_eq!(
        missing.error().and_then(std::io::Error::raw_os_error),
        Some(libc::ENOENT)
    );

    // The arena: libbpf's mapping of its 4 pages, made at load; a page is allocated on touch.
    let arena = object
        .map_memory(&b, c"arena")
        .expect("an arena answers its mapping");
    assert_eq!(arena.len(), 4 * 4096);
    assert_eq!(
        word(&arena, 0).load(Ordering::Relaxed),
        0,
        "a fresh page is zeroed"
    );
    word(&arena, 0).store(0xa5, Ordering::Relaxed);
    word(&arena, 1024).store(0xa6, Ordering::Relaxed);
    assert_eq!(word(&arena, 0).load(Ordering::Relaxed), 0xa5);
    assert_eq!(stats.object_counts(), 3);

    // The handle goes first: the map and the arena stay, kept by the two counts.
    drop(object);
    assert_eq!(watch.of("bpf.bpf_object__close").entered, 0);
    assert_eq!(stats.object_counts(), 2);
    word(&stats, 3).store(9, Ordering::Relaxed);
    assert_eq!(word(&stats, 3).load(Ordering::Relaxed), 9);
    assert_eq!(word(&arena, 1024).load(Ordering::Relaxed), 0xa6);
    drop(stats);
    assert_eq!(watch.of("bpf.bpf_object__close").entered, 0);
    drop(arena);
    assert_eq!(
        watch.of("bpf.bpf_object__close"),
        Seen::ONCE,
        "the last count closes it"
    );
    println!(
        "map memory: array 4096 bytes and arena 16384 bytes shared, both outlived their object handle"
    );
}

/// No page of such an arena's range is sure to be there, so no range is answered.
#[test]
fn an_arena_whose_missing_pages_fault_is_refused() {
    if pair("an_arena_whose_missing_pages_fault_is_refused").is_none() {
        return;
    }
    let w = observed! { observer: Watch::family("bpf") };
    let b = bpf(&w).expect("libbpf, where the run was given the right");
    let spec = ObjectSpec {
        bytes: FAULTS,
        name: Some(c"faults"),
        sizes: &[],
        log: None,
    };
    // SAFETY: a committed fixture.
    let object = unsafe { Object::new(&b, spec) }.expect("the fixture loads");
    match object.map_memory(&b, c"arena") {
        Err(MapError::NotMappable { kind, flags }) => {
            let declared = devlib_bpf::BPF_F_MMAPABLE | devlib_bpf::BPF_F_SEGV_ON_FAULT;
            assert_eq!((kind, flags), (abi::bpf_map_type::ARENA, declared));
        }
        other => panic!("an arena whose missing pages fault: {other:?}"),
    }
    assert_eq!(object.counts(), 1, "no count was taken");
    println!("map memory: an arena declared BPF_F_SEGV_ON_FAULT is refused");
}
