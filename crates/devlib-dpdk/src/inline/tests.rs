//! The allocation's paths over a pool made of plain memory, with a dequeue written here: which
//! objects come out, in which order, and what the cache is left holding.

#![expect(
    clippy::multiple_unsafe_ops_per_block,
    reason = "a fixture's parts are raw pointers, set up and read in runs under one contract"
)]

use core::ffi::{c_int, c_uint, c_void};
use core::ptr;

use super::{reset, take};
use crate::abi;

/// What the pool driver has, and every count it was asked for.
#[derive(Default)]
struct Backing {
    free: Vec<*mut c_void>,
    asked: Vec<c_uint>,
}

/// A pool driver's dequeue: all or none, the last object first.
unsafe extern "C" fn dequeue(mp: *mut abi::rte_mempool, to: *mut *mut c_void, n: c_uint) -> c_int {
    // SAFETY: the pool is a test's, whose driver data is its `Backing`.
    let backing = unsafe { &mut *(*mp).pool_data.cast::<Backing>() };
    backing.asked.push(n);
    if backing.free.len() < n as usize {
        return -crate::codes::ENOBUFS.get();
    }
    for i in 0..n as usize {
        let object = backing.free.pop().unwrap_or(ptr::null_mut());
        // SAFETY: the caller gives room for `n`.
        unsafe { to.add(i).write(object) };
    }
    0
}

/// The `i`th object: an address nothing reads through.
fn object(i: usize) -> *mut c_void {
    ptr::without_provenance_mut(0x1000 + i * 0x100)
}

/// A pool of `objects` objects with one lcore's cache of `cache_size`, already holding `cached`
/// more objects (numbered from 9000 up).
///
/// Its parts point at each other as C's do, so each is held by its raw pointer alone, from
/// its allocation to the drop.
struct Fixture {
    ops: *mut abi::rte_mempool_ops_table,
    pool: *mut abi::rte_mempool,
    cache: *mut abi::rte_mempool_cache,
    backing: *mut Backing,
}

/// A zeroed `T` on the heap, by its raw pointer.
///
/// # Safety
///
/// All zeros is a `T`.
unsafe fn zeroed<T>() -> *mut T {
    // SAFETY: the caller's contract.
    Box::into_raw(unsafe { Box::<T>::new_zeroed().assume_init() })
}

impl Fixture {
    fn new(objects: usize, cache_size: u32, cached: u32) -> Self {
        // SAFETY: (the three) C structures of integers, pointers and optional functions, for
        // which all zeros is a value.
        let ops = unsafe { zeroed::<abi::rte_mempool_ops_table>() };
        // SAFETY: as above.
        let pool = unsafe { zeroed::<abi::rte_mempool>() };
        // SAFETY: as above.
        let cache = unsafe { zeroed::<abi::rte_mempool_cache>() };
        let backing = Box::into_raw(Box::new(Backing {
            free: (0..objects).map(object).collect(),
            asked: Vec::new(),
        }));
        // SAFETY: each pointer is a live allocation of this function's own.
        unsafe {
            // The pool's driver is the table's third.
            (*ops).ops[2].dequeue = Some(dequeue);
            (*ops).num_ops = 3;
            ((*cache).size, (*cache).len) = (cache_size, cached);
            for i in 0..cached as usize {
                (*cache).objs[i] = object(9000 + i);
            }
            (*pool).ops_index = 2;
            (*pool).cache_size = cache_size;
            (*pool).pool_data = backing.cast();
            (*pool).local_cache = cache;
        }
        Self {
            ops,
            pool,
            cache,
            backing,
        }
    }

    /// Takes `n` objects as lcore `lcore`; the answer, and what was written.
    fn take(&mut self, lcore: c_uint, n: u32) -> (c_int, Vec<*mut c_void>) {
        let mut to = vec![ptr::null_mut(); n as usize];
        // SAFETY: the pool, its cache and the table are this fixture's, and `to` has room.
        let code = unsafe { take(self.ops, lcore, self.pool, to.as_mut_ptr(), n) };
        (code, to)
    }

    /// Every count the pool driver was asked for.
    fn asked(&self) -> Vec<c_uint> {
        // SAFETY: the allocation is live, and nothing else reads it now.
        unsafe { (*self.backing).asked.clone() }
    }

    /// How many objects the pool driver still has.
    fn left(&self) -> usize {
        // SAFETY: as above.
        unsafe { (*self.backing).free.len() }
    }

    /// How many objects the cache holds.
    fn cached(&self) -> u32 {
        // SAFETY: as above.
        unsafe { (*self.cache).len }
    }

    /// The cache's `i`th object, from the bottom.
    fn slot(&self, i: usize) -> *mut c_void {
        // SAFETY: as above.
        unsafe { (*self.cache).objs[i] }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // SAFETY: each pointer came from `Box::into_raw` in `new`, and is freed once, here.
        unsafe {
            drop(Box::from_raw(self.ops));
            drop(Box::from_raw(self.pool));
            drop(Box::from_raw(self.cache));
            drop(Box::from_raw(self.backing));
        }
    }
}

#[test]
fn a_request_the_cache_holds_comes_from_its_top_and_asks_the_pool_nothing() {
    let mut f = Fixture::new(100, 32, 32);
    let (code, got) = f.take(0, 8);
    assert_eq!(code, 0);
    let hottest: Vec<_> = (0..8).map(|i| object(9000 + 31 - i)).collect();
    assert_eq!(got, hottest, "the last put in, first");
    assert_eq!((f.cached(), f.asked()), (24, Vec::<c_uint>::new()));
}

#[test]
fn a_request_past_the_cache_refills_it_and_takes_the_rest_from_its_top() {
    let mut f = Fixture::new(100, 32, 4);
    let (code, got) = f.take(0, 10);
    assert_eq!(code, 0);
    assert_eq!(
        f.asked(),
        [32 + 6],
        "one dequeue: a full cache and the rest"
    );
    assert_eq!(f.cached(), 32, "the cache is left full");
    // The four it had, hottest first; then the six from the top of the refill.
    let had: Vec<_> = (0..4).map(|i| object(9000 + 3 - i)).collect();
    assert_eq!(&got[..4], &had[..]);
    // The driver handed out objects 99 down to 62 into the cache's slots 0 to 37.
    let rest: Vec<_> = (0..6).map(|i| object(99 - (37 - i))).collect();
    assert_eq!(&got[4..], &rest[..]);
    assert_eq!(
        f.slot(31),
        object(99 - 31),
        "the next hottest is still there"
    );
    assert_eq!(f.left(), 100 - 38);
}

#[test]
fn a_rest_too_long_for_the_cache_comes_straight_from_the_pool() {
    let mut f = Fixture::new(1000, 32, 4);
    let (code, got) = f.take(0, 604);
    assert_eq!(code, 0);
    assert_eq!(f.asked(), [600], "no refill: the cache has no room for it");
    assert_eq!(f.cached(), 0);
    assert_eq!(got[3], object(9000));
    assert_eq!((got[4], got[603]), (object(999), object(400)));
}

#[test]
fn a_pool_without_caches_and_a_thread_without_an_lcore_ask_the_pool_alone() {
    let mut f = Fixture::new(10, 0, 0);
    assert_eq!(f.take(0, 3).0, 0);
    assert_eq!(f.asked(), [3]);
    let mut f = Fixture::new(10, 32, 8);
    let (code, got) = f.take(abi::LCORE_ID_ANY, 3);
    assert_eq!((code, got[0]), (0, object(9)));
    assert_eq!(
        (f.asked(), f.cached()),
        (vec![3], 8),
        "no lcore, so no cache is touched"
    );
}

#[test]
fn a_failed_refill_falls_back_to_the_pool_and_a_failure_puts_the_cache_back() {
    // The pool cannot fill the cache and the rest, and can give the rest alone.
    let mut f = Fixture::new(20, 32, 4);
    let (code, got) = f.take(0, 14);
    assert_eq!(code, 0);
    assert_eq!(f.asked(), [32 + 10, 10]);
    assert_eq!((f.cached(), got[4], f.left()), (0, object(19), 10));
    // The pool cannot give even the rest: nothing is handed out.
    let mut f = Fixture::new(10, 32, 4);
    let (code, _) = f.take(0, 20);
    assert_eq!(code, -crate::codes::ENOBUFS.get());
    assert_eq!(f.asked(), [32 + 16, 16]);
    assert_eq!(
        f.cached(),
        4,
        "what was copied from the cache is still in it"
    );
    for i in 0..4 {
        assert_eq!(f.slot(i), object(9000 + i));
    }
    assert_eq!(f.left(), 10, "all or none");
}

#[test]
fn a_reset_puts_back_what_a_port_and_a_program_wrote() {
    // SAFETY: a C structure of integers and pointers, for which all zeros is a value.
    let mut m: abi::rte_mbuf = unsafe { core::mem::zeroed() };
    let pinned = abi::RTE_MBUF_F_EXTERNAL;
    (m.pkt_len, m.data_len, m.data_off, m.port, m.buf_len) = (64, 64, 0, 3, 2176);
    (
        m.ol_flags,
        m.packet_type,
        m.vlan_tci,
        m.vlan_tci_outer,
        m.tx_offload,
    ) = (pinned | 5, 9, 5, 6, 7);
    (m.refcnt, m.nb_segs) = (1, 1);
    // SAFETY: the header is this test's own.
    unsafe { reset(&raw mut m) };
    assert_eq!(
        (m.pkt_len, m.data_len, m.data_off, m.port),
        (0, 0, 128, u16::MAX)
    );
    assert_eq!(
        (m.packet_type, m.vlan_tci, m.vlan_tci_outer, m.tx_offload),
        (0, 0, 0, 0)
    );
    assert_eq!(
        m.ol_flags, pinned,
        "only the flag of a pinned buffer outlives a reset"
    );
    assert_eq!(
        (m.refcnt, m.nb_segs, m.buf_len),
        (1, 1, 2176),
        "what a free packet has right stays"
    );
    // A buffer shorter than the headroom is all headroom.
    m.buf_len = 64;
    // SAFETY: as above.
    unsafe { reset(&raw mut m) };
    assert_eq!(m.data_off, 64);
}
