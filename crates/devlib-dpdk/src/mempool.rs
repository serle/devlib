//! A pool of packets, owned and counted: [`Mempool`], declared by a [`MempoolSpec`].

use core::ffi::{CStr, c_int, c_uint, c_void};
use core::fmt;
use core::ptr::NonNull;
use std::io;

use devlib::errno::EPERM;
use devlib::{Binds, Counted, Creator, EndRefusal, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{
    Bound, rte_mempool_free, rte_mempool_in_use_count, rte_mempool_mem_iter,
    rte_pktmbuf_pool_create,
};
use crate::codes::errno;
use crate::eal::Eal;
use crate::error::{CreateError, DestroyError, NotEnded};

/// One memory chunk of a pool (`struct rte_mempool_memhdr`): virtually and physically
/// contiguous, the pool's own or an external range's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chunk {
    /// Where it starts.
    pub addr: NonNull<u8>,
    /// Its address as a device sees it.
    pub iova: u64,
    /// Its length in bytes.
    pub len: usize,
}

/// Collects one chunk into the `Vec<Chunk>` at `opaque`.
///
/// # Safety
///
/// `opaque` is the `Vec<Chunk>` `chunks` passed, alive and not otherwise borrowed for the call;
/// `memhdr` is a chunk header DPDK hands it.
unsafe extern "C" fn collect(
    _: *mut abi::rte_mempool,
    opaque: *mut c_void,
    memhdr: *mut abi::rte_mempool_memhdr,
    _: c_uint,
) {
    // SAFETY: the contract above; DPDK runs this inside `rte_mempool_mem_iter`, on the calling
    // thread, where `chunks` holds the vector exclusively.
    let found = unsafe { &mut *opaque.cast::<Vec<Chunk>>() };
    // SAFETY: DPDK hands a live header of the pool.
    let header = unsafe { &*memhdr };
    if let Some(addr) = NonNull::new(header.addr.cast::<u8>()) {
        found.push(Chunk {
            addr,
            iova: header.iova,
            len: header.len,
        });
    }
}

/// A pool, declared: its name, how many packets, and the room in each.
#[derive(Clone, Copy, Debug)]
pub struct MempoolSpec<'a> {
    /// The pool's name, unique in the process: at most 25 bytes.
    pub name: &'a CStr,
    /// How many packets. One less than a power of two wastes no room in the pool's ring.
    pub packets: u32,
    /// How many packets each lcore keeps to itself; 0 for no caches. At most 512, and at most
    /// two thirds of `packets`.
    pub cache: u32,
    /// The bytes of the application's own between a packet's header and its data.
    pub private: u16,
    /// The bytes of each packet's data buffer, headroom included.
    pub room: u16,
    /// The NUMA node the memory comes from; `None` for any.
    pub node: Option<u32>,
}

/// The pool a [`Mempool`] counts.
pub(crate) struct Pool<W: World> {
    pub(crate) raw: NonNull<abi::rte_mempool>,
    /// The environment the pool is in: held so it is not cleaned up while the pool lives.
    pub(crate) eal: Eal<W>,
    pub(crate) free: Bound<W, One<rte_mempool_free>>,
    pub(crate) in_use: Bound<W, One<rte_mempool_in_use_count>>,
    /// What the packets' buffers are in, where it is not the pool's own memory (a count of an
    /// [`External`](crate::External) registration): only held, and dropped after the pool is
    /// freed.
    #[expect(dead_code, reason = "held for its drop, never read")]
    pub(crate) buffers: Option<Box<dyn Send + Sync>>,
}

// SAFETY: a pool is DPDK's own shared structure: any thread may allocate from it, count it and
// free it.
unsafe impl<W: World> Send for Pool<W> {}
// SAFETY: `&Pool` only reads the pointer and counts.
unsafe impl<W: World> Sync for Pool<W> {}

impl<W: World> Pool<W> {
    /// How many packets are out, asked through `always()`: an end's question is not refused.
    fn out(&self) -> c_uint {
        // SAFETY: the pool is live: its last count is being ended, so it is not yet freed.
        unsafe {
            self.in_use
                .always()
                .rte_mempool_in_use_count(self.raw.as_ptr())
        }
    }
}

impl<W: World> Undo for Pool<W> {
    const WHAT: &str = "rte_mempool";
    type World = W;
    fn world(&self) -> &W {
        self.free.world()
    }
    fn undo(&mut self) -> Undone {
        if self.out() != 0 {
            // Freeing it would unmap packets something still holds: the pool is leaked, and
            // keeps its count of the environment, whose cleanup would unmap them too.
            return Undone::Kept("packets of it are still out");
        }
        // SAFETY: the last count is going, no packet of the pool is out, and this process
        // made it.
        unsafe { self.free.always().rte_mempool_free(self.raw.as_ptr()) };
        Undone::Done
    }
}

/// A pool of packets, owned and counted: its last count frees the pool, if every packet is
/// back.
///
/// `rte_mempool_free` unmaps the pool's memory whoever still holds a packet of it, so the last
/// count asks first how many are out:
///
/// | At the last count's drop | What happens |
/// |---|---|
/// | every packet is back | the pool is freed; the call is told to the world and always made |
/// | packets are out, in the program's hands | the pool is leaked |
/// | in a forked child | nothing |
///
/// A port whose queues take packets from the pool holds a count of it ([`Port`](crate::Port)),
/// so the pool outlives the port's queues. `Clone` adds a count. [`free`](Self::free) ends the
/// last count now, and answers how many packets were out. It holds a count of its [`Eal`].
pub struct Mempool<W: World> {
    pub(crate) counted: Counted<Pool<W>>,
}

impl<W: World> Mempool<W> {
    /// Creates the pool `spec` declares in `eal`'s environment, holding a count of it.
    ///
    /// # Errors
    ///
    /// `EPERM` in a process that did not start the EAL (a forked child, which may make nothing
    /// in the parent's environment), and no call is made. Otherwise the library's failure, as
    /// `rte_errno` has it: `ENOMEM`, `ENOSPC`, `EEXIST` for a name already taken, `EINVAL` for
    /// a spec DPDK refuses. The spec comes back in the error.
    #[track_caller]
    pub fn new<'a, T>(
        lib: &Bound<W, T>,
        eal: &Eal<W>,
        spec: MempoolSpec<'a>,
    ) -> Result<Self, CreateError<MempoolSpec<'a>>>
    where
        T: Binds<rte_pktmbuf_pool_create>
            + Binds<rte_mempool_free>
            + Binds<rte_mempool_in_use_count>,
    {
        let Some(creator) = Creator::over(lib.world(), [eal.creator()]) else {
            return Err(CreateError {
                entry: rte_pktmbuf_pool_create::ENTRY,
                spec,
                source: io::Error::from_raw_os_error(EPERM.get()),
            });
        };
        // `SOCKET_ID_ANY` is -1; a node past `c_int` is no node, which DPDK refuses itself.
        let node = spec
            .node
            .map_or(-1, |node| c_int::try_from(node).unwrap_or(c_int::MAX));
        // SAFETY: the EAL is started (`eal` holds it), and the name is a C string for the
        // length of the call, which DPDK copies.
        let raw = unsafe {
            lib.rte_pktmbuf_pool_create(
                spec.name.as_ptr(),
                spec.packets,
                spec.cache,
                spec.private,
                spec.room,
                node,
            )
        };
        let Some(raw) = NonNull::new(raw) else {
            let source = match errno(lib.world()) {
                Ok(code) => io::Error::from_raw_os_error(code),
                Err(unread) => io::Error::other(unread),
            };
            return Err(CreateError {
                entry: rte_pktmbuf_pool_create::ENTRY,
                spec,
                source,
            });
        };
        Ok(Self {
            counted: Counted::with_creator(
                Pool {
                    raw,
                    eal: eal.clone(),
                    free: lib.only::<rte_mempool_free>(),
                    in_use: lib.only::<rte_mempool_in_use_count>(),
                    buffers: None,
                },
                creator,
            ),
        })
    }

    /// The raw pool, never null, for a queue's setup and for allocating. Never pass it to
    /// `rte_mempool_free`: drop the `Mempool` instead.
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::rte_mempool {
        self.counted.raw.as_ptr()
    }

    /// How many packets are out of the pool: in a queue, or in the program's hands. It walks
    /// every lcore's cache, and may be stale while others allocate.
    #[must_use]
    #[track_caller]
    pub fn in_use(&self) -> c_uint {
        // SAFETY: the pool is live: this value holds a count of it.
        unsafe {
            self.counted
                .in_use
                .rte_mempool_in_use_count(self.counted.raw.as_ptr())
        }
    }

    /// The environment the pool is in.
    #[must_use]
    pub fn eal(&self) -> &Eal<W> {
        &self.counted.eal
    }

    /// How many counts are held: this one, its clones, and the ports over it.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// The process that made it: the one whose last count undoes it, and the one that may
    /// make anything over it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// The pool's memory chunks (`rte_mempool_mem_iter`), in order: what a device that reaches
    /// the pool's buffers must be given.
    ///
    /// # Errors
    ///
    /// `EPERM` in a forked child, where no call is made.
    pub fn chunks<T: Binds<rte_mempool_mem_iter>>(
        &self,
        lib: &Bound<W, T>,
    ) -> io::Result<Vec<Chunk>> {
        if !self.creator().has_current_pid(lib.world()) {
            return Err(io::Error::from_raw_os_error(EPERM.get()));
        }
        let mut found: Vec<Chunk> = Vec::new();
        // SAFETY: the pool is live while `&self` is; `collect` reads each header and pushes to
        // `found`, which nothing else borrows during the call, and does not unwind (a push that
        // cannot allocate aborts).
        unsafe {
            lib.rte_mempool_mem_iter(self.as_ptr(), collect, (&raw mut found).cast::<c_void>());
        }
        Ok(found)
    }

    /// Frees the pool now, if this is its last count and every packet is back.
    ///
    /// # Errors
    ///
    /// Nothing was freed, and the pool comes back beside the reason: [`NotEnded::Shared`]
    /// while another count is held (a clone, or a port over it), [`NotEnded::Forked`] in a
    /// forked child, [`NotEnded::StillOut`] with packets out.
    #[track_caller]
    pub fn free(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|pool| {
                let packets = pool.out();
                if packets != 0 {
                    return Err(NotEnded::StillOut { packets });
                }
                // SAFETY: the last count, in the process that made it; no packet is out.
                unsafe { pool.free.always().rte_mempool_free(pool.raw.as_ptr()) };
                Ok(())
            })
            .map_err(|(counted, why)| DestroyError {
                owner: Self { counted },
                source: match why {
                    EndRefusal::Shared => NotEnded::Shared,
                    EndRefusal::Forked => NotEnded::Forked,
                    EndRefusal::Failed(e) => e,
                },
            })
    }
}

impl<W: World> Clone for Mempool<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Mempool<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mempool")
            .field("raw", &self.counted.raw)
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use core::ffi::c_void;
    use core::ptr;

    use super::{Chunk, collect};
    use crate::abi;

    #[test]
    fn each_chunk_with_an_address_is_collected() {
        let mut found: Vec<Chunk> = Vec::new();
        let mut room = [0_u8; 32];
        let mut header = abi::rte_mempool_memhdr {
            next: ptr::null_mut(),
            mp: ptr::null_mut(),
            addr: room.as_mut_ptr().cast::<c_void>(),
            iova: 0x2000,
            len: 32,
            free_cb: ptr::null_mut(),
            opaque: ptr::null_mut(),
        };
        let opaque = (&raw mut found).cast::<c_void>();
        // SAFETY: `opaque` is the vector, borrowed by nothing else; the header is live.
        unsafe { collect(ptr::null_mut(), opaque, &raw mut header, 0) };
        header.addr = ptr::null_mut();
        // SAFETY: as above; a header with no address is skipped.
        unsafe { collect(ptr::null_mut(), opaque, &raw mut header, 1) };
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].iova, found[0].len), (0x2000, 32));
        assert_eq!(found[0].addr.as_ptr(), room.as_mut_ptr());
    }
}
