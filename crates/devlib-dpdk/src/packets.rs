//! A burst of packets, owned: [`Packets`].

use core::ffi::{c_int, c_uint};
use core::fmt;
use core::mem::{self, ManuallyDrop};
use core::ptr;

use devlib::{Binds, One, ThreadLocal};
use worldports::World;

use crate::abi::rte_mbuf;
use crate::catalogue::{
    Bound, rte_eth_call_rx_callbacks, rte_eth_call_tx_callbacks, rte_eth_fp_ops,
    rte_mempool_ops_table, rte_pktmbuf_free_bulk,
};
use crate::mempool::Mempool;

/// Up to `N` packets, owned, in an array inside itself. Dropping it gives what is left back to
/// the pools, in one call.
///
/// ```text
///            receive / allocate              send: the port took k
///  empty ──────────────────────► n packets ───────────────────────► n - k packets, the last ones
///    ▲                               │                                        │
///    └───────── clear, drop ─────────┴────────────────────────────────────────┘
/// ```
///
/// - Only an answer hands packets over. `receive` counts packets after the call has returned;
///   `send` puts all of them out of the drop's reach before the call and takes the rest back
///   after. So if an observer panics, packets leak, and none is freed twice.
/// - It does not look for a fork, since its drop is on the fast path. A forked child must end
///   by `_exit` or `exec`, and never by unwinding or by returning from `main`: a child that
///   merely drops a `Packets` it inherited gives the parent's packets back to a pool in shared
///   (huge-page) memory, and the parent then holds packets that are also free. [`Mempool`], whose
///   drop is cold, does look, and does nothing in a child.
/// - `N` is from 1 to 65,535, the longest burst DPDK takes; another does not build.
/// - Neither `Copy` nor `Clone`: one value owns each packet.
///
/// A program with a batch type of its own keeps it, and calls `rx_burst`, `tx_burst` and
/// `alloc_bulk` themselves.
pub struct Packets<W: World, const N: usize> {
    free: Bound<W, One<rte_pktmbuf_free_bulk>>,
    len: u16,
    held: [*mut rte_mbuf; N],
}

impl<W: World, const N: usize> Packets<W, N> {
    /// `N`, as DPDK counts a burst.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "asserted to fit on the line above"
    )]
    const ROOM: u16 = {
        assert!(
            N >= 1 && N <= u16::MAX as usize,
            "a burst is from 1 to 65,535 packets"
        );
        N as u16
    };

    /// No packets, with room for `N`.
    #[inline]
    pub fn new<T>(lib: &Bound<W, T>) -> Self
    where
        T: Binds<rte_pktmbuf_free_bulk>,
    {
        // Named here so that a wrong `N` fails where the value is made.
        let _: u16 = Self::ROOM;
        Self {
            free: lib.only::<rte_pktmbuf_free_bulk>(),
            len: 0,
            held: [ptr::null_mut(); N],
        }
    }

    /// How many packets are held.
    #[inline(always)]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len as usize
    }

    /// Whether none is held.
    #[inline(always)]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The packets held, in order.
    #[inline(always)]
    #[must_use]
    pub fn as_slice(&self) -> &[*mut rte_mbuf] {
        // SAFETY: `len` is at most `N`.
        unsafe { self.held.get_unchecked(..self.len as usize) }
    }

    /// Receives into the room that is left; it answers how many arrived. They follow the
    /// packets already held.
    ///
    /// # Safety
    ///
    /// `rx_burst`'s contract: the EAL was started in this process, never in a parent this one
    /// was forked from; `port` is started and `queue` was set up on it; one thread at a time
    /// uses the queue; no thread starts, stops, configures or closes the port meanwhile.
    #[inline(always)]
    #[track_caller]
    pub unsafe fn receive<T>(&mut self, lib: &Bound<W, T>, port: u16, queue: u16) -> u16
    where
        T: Binds<rte_eth_fp_ops> + Binds<rte_eth_call_rx_callbacks>,
    {
        // SAFETY: `len` is at most `N`.
        let room = unsafe { self.held.get_unchecked_mut(self.len as usize..) };
        // SAFETY: the caller's contract.
        let received = unsafe { lib.rx_burst(port, queue, room) };
        // Counted only now: a panic inside the call leaves them out of the drop's reach.
        self.len += received;
        received
    }

    /// Fills the room that is left from `pool`, each packet reset: all of it, or none. It
    /// answers 0, or a negated errno with nothing taken (`ENOBUFS` or `ENOENT`).
    ///
    /// # Safety
    ///
    /// `alloc_bulk`'s contract: `lcore` is the calling thread's own handle, and the EAL was
    /// started in this process.
    #[inline(always)]
    #[track_caller]
    pub unsafe fn allocate<T>(
        &mut self,
        lib: &Bound<W, T>,
        lcore: &ThreadLocal<'_, c_uint>,
        pool: &Mempool<W>,
    ) -> c_int
    where
        T: Binds<rte_mempool_ops_table>,
    {
        // SAFETY: `len` is at most `N`.
        let room = unsafe { self.held.get_unchecked_mut(self.len as usize..) };
        // SAFETY: the caller's contract; the pool is live while its owner is borrowed.
        let code = unsafe { lib.alloc_bulk(lcore, pool.as_ptr(), room) };
        if code == 0 {
            // All or none: the room is full.
            self.len = Self::ROOM;
        }
        code
    }

    /// Sends every packet held; it answers how many the port took, from the front. The rest
    /// stay, in order.
    ///
    /// Beside the burst itself this costs a move of the packets the port did not take to the
    /// front (a `memmove`, taken only when some were left) and the bounds check of that move.
    /// A program that counts those cycles keeps its own array and calls `tx_burst` itself.
    ///
    /// # Safety
    ///
    /// `tx_burst`'s contract: as [`receive`](Self::receive), for a transmit queue, and no
    /// transmit callback on the queue frees packets.
    #[inline(always)]
    #[track_caller]
    pub unsafe fn send<T>(&mut self, lib: &Bound<W, T>, port: u16, queue: u16) -> u16
    where
        T: Binds<rte_eth_fp_ops> + Binds<rte_eth_call_tx_callbacks>,
    {
        // All of them out of the drop's reach first: a panic inside the call leaks them.
        let held = mem::take(&mut self.len);
        // SAFETY: `held` is at most `N`.
        let packets = unsafe { self.held.get_unchecked_mut(..held as usize) };
        // SAFETY: the caller's contract; each packet is this value's own.
        let sent = unsafe { lib.tx_burst(port, queue, packets) };
        // The port took the first `sent`; the rest come back, to the front.
        if sent != 0 && sent < held {
            self.held.copy_within(sent as usize..held as usize, 0);
        }
        self.len = held - sent.min(held);
        sent
    }

    /// Gives every packet held back to its pool, in one call that is always made.
    #[inline]
    #[track_caller]
    pub fn clear(&mut self) {
        let held = mem::take(&mut self.len);
        if held == 0 {
            return;
        }
        // SAFETY: the first `held` packets are this value's own, and are not used again.
        unsafe {
            self.free
                .always()
                .rte_pktmbuf_free_bulk(self.held.as_mut_ptr(), c_uint::from(held));
        }
    }

    /// The packets, for a program that passes them on: the array, and how many of it are
    /// packets. Nothing frees them any more.
    #[inline]
    #[must_use]
    pub fn into_raw(self) -> ([*mut rte_mbuf; N], usize) {
        let this = ManuallyDrop::new(self);
        // SAFETY: the field is moved out once, and `this` is never dropped.
        drop(unsafe { ptr::read(&raw const this.free) });
        (this.held, this.len as usize)
    }
}

impl<W: World, const N: usize> Drop for Packets<W, N> {
    #[inline]
    fn drop(&mut self) {
        self.clear();
    }
}

impl<W: World, const N: usize> fmt::Debug for Packets<W, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Packets")
            .field("len", &self.len)
            .field("room", &N)
            .finish_non_exhaustive()
    }
}
