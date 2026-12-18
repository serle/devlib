//! The kept duplicate: how a family hands a descriptor to an import whose failure may or may
//! not close it.
//!
//! Drivers differ here. Vulkan's specification says a successful import takes the descriptor
//! and a failed one leaves it to the program, yet the A1000 closed it on some failures and not
//! others, and llvmpipe kept it open even on a dma-buf success; CUDA's `cuImportExternalMemory`
//! closed one of the wrong kind on failure. So the import is given a number the program gave
//! up, and a duplicate is kept: after a failure the number is closed only if `kcmp` says it is
//! still the duplicate's file, and the duplicate goes back to the caller as the descriptor it
//! gave. On success the duplicate is closed, and the number is never touched again.
//!
//! `kcmp` compares files, not numbers: had the driver closed the number, another thread's `dup`
//! of the same file (or a second export of the same dma-buf) could take it, and `kcmp` would
//! answer "same file" for that thread's descriptor. So the number given is placed high
//! (`os.dup_cloexec_from`, a floor [`RESERVE`] below the soft `RLIMIT_NOFILE`). Two conditions
//! keep every other descriptor out of that range:
//!
//! 1. **The table below the floor has room.** `open`, `dup` and every export take the lowest
//!    free number, so they land in the reserve only once every number below the floor is in
//!    use: each import's `# Safety` asks that fewer than the soft limit less [`RESERVE`]
//!    descriptors are open.
//! 2. **No other placement runs at once.** devlib's own imports place numbers in the same
//!    range, so a [`GivenUp`] holds one process-wide lock from [`give_up`] until it is settled
//!    or its import succeeded: two imports, in any family, never interleave. What is left is a
//!    `dup2` or `F_DUPFD` aimed at that range by the program's own code on another thread,
//!    which each import's `# Safety` excludes.
//!
//! A driver that keeps the number after a success (llvmpipe does, for a dma-buf, for the
//! memory's life) holds a slot of the reserve as long as it keeps it: after [`RESERVE`] such
//! imports live at once, [`give_up`] answers [`Refused::Reserve`]. [`kept`] counts every number
//! a driver kept, ever: an upper bound on the reserve's live use, since a driver's later close
//! of its number is not seen.
//!
//! The settle needs `kcmp`, which a kernel built without `CONFIG_CHECKPOINT_RESTORE` lacks:
//! there a settle cannot tell whether the driver closed the number, and leaves it open, for
//! good (a leaked number, never a closed one of someone else's).
//!
//! ```text
//!   fd ──dup──► keep               the caller's descriptor, from here on
//!    ├─dup from the floor─► number ──► the import
//!    └─closed                         ok:     succeeded: drop keep; the driver owns the number
//!                                     failed: settle_failed: kcmp(keep, number) == Equal → close it
//!                                             keep back to the caller
//! ```
//!
//! The caller's descriptor is closed by [`give_up`]; what comes back after a failure is the
//! duplicate: another number, with `FD_CLOEXEC` set even where the caller's was clear.

use core::cmp::Ordering;
use core::marker::PhantomData;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering as Atomic};
use core::time::Duration;
use std::io;
use std::os::fd::{AsRawFd, IntoRawFd, RawFd};
use std::sync::MutexGuard;
use std::{process, thread};

use worldports::{AsDescriptor, FdOf, IntoOwnedFd, LendFd, Os, RlimitResource, ShareFds, World};

use crate::errno::EMFILE;

/// How far below the soft `RLIMIT_NOFILE` the given number is placed.
///
/// The top of the table is left to imports. A driver that keeps the number after a success
/// holds a slot of it for as long as it keeps the number.
pub const RESERVE: RawFd = 64;

/// The lowest floor [`give_up`] places at: a soft limit under this plus [`RESERVE`] leaves the
/// table too small to keep the reserve apart from ordinary descriptors.
pub const LOWEST_FLOOR: RawFd = 256;

/// The placing lock, held from [`give_up`] to the end of the import, so that devlib's imports
/// never place at once: the pid of the process holding it, or 0. The holder is a pid and not a
/// flag so that a child forked while another thread of its parent held the lock (the thread
/// does not exist in the child, and would never release it) sees a holder that is not itself,
/// and is refused [`Refused::Forked`] instead of waiting for ever.
static PLACING: AtomicU32 = AtomicU32::new(0);

/// The placing lock, held: released on drop.
#[derive(Debug)]
struct Placing {
    /// Neither `Send` nor `Sync` changes from the mutex guard it replaces.
    _guard: PhantomData<MutexGuard<'static, ()>>,
}

impl Placing {
    /// Takes the lock, waiting while another thread of this process holds it; `None` where
    /// the holder is another process: the lock was held when this process was forked.
    fn take() -> Option<Self> {
        let me = process::id();
        let mut spins = 0_u32;
        loop {
            match PLACING.compare_exchange_weak(0, me, Atomic::Acquire, Atomic::Relaxed) {
                Ok(_) => {
                    return Some(Self {
                        _guard: PhantomData,
                    });
                }
                Err(holder) if holder != 0 && holder != me => return None,
                Err(_) => {}
            }
            // An import holds it for a driver call or two: yield, then sleep briefly.
            spins = spins.saturating_add(1);
            if spins < 64 {
                thread::yield_now();
            } else {
                thread::sleep(Duration::from_micros(50));
            }
        }
    }
}

impl Drop for Placing {
    fn drop(&mut self) {
        PLACING.store(0, Atomic::Release);
    }
}

/// How many numbers drivers kept open after a successful import, in this process.
static KEPT: AtomicU64 = AtomicU64::new(0);

/// How many numbers drivers kept open after a successful import, in this process, ever.
///
/// An upper bound on how many hold the reserve now: each holds a slot until its driver closes
/// it, which nothing observes.
#[must_use]
pub fn kept() -> u64 {
    KEPT.load(Atomic::Relaxed)
}

/// Why a descriptor could not be given up. The descriptor comes back with it.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Refused {
    /// No number is free in the reserve at the top of the table: imports a driver kept fill
    /// it ([`kept`] bounds how many), or the program placed descriptors there; or the table below
    /// it is full, so that an ordinary descriptor lands in it.
    #[error(
        "no descriptor number is free in the import reserve ({RESERVE} below the soft RLIMIT_NOFILE)"
    )]
    Reserve,
    /// The soft `RLIMIT_NOFILE` is under [`LOWEST_FLOOR`] plus [`RESERVE`]: raise it.
    #[error("the soft RLIMIT_NOFILE {soft} is too low to keep an import reserve")]
    Limit {
        /// The soft limit read.
        soft: u64,
    },
    /// The world cannot give the descriptor up: it has no real descriptor behind it.
    #[error("the world has no real descriptor to give up")]
    Unsupported,
    /// This process was forked while another thread of its parent held the placing lock,
    /// which no thread of this process will release: nothing is placed here.
    #[error("forked while the import placing lock was held")]
    Forked,
    /// A call of the world failed.
    #[error(transparent)]
    Os(#[from] io::Error),
}

/// A descriptor given up to an import: the number the import takes, and the duplicate kept.
///
/// It holds the process-wide placing lock until it is consumed: by [`succeeded`] after the
/// import took the number, or by [`settle_failed`] after the import failed. Dropped without
/// either, the number is left as it is, open or not (the import may hold it): never closed.
///
/// Only [`give_up`] makes one: a number of the caller's choosing cannot be settled.
///
/// ```compile_fail,E0451
/// # use std::os::fd::OwnedFd;
/// fn forge(keep: OwnedFd) -> devlib::handover::GivenUp<OwnedFd> {
///     devlib::handover::GivenUp { number: 3, keep } // error[E0451]: the fields are private
/// }
/// ```
///
/// [`succeeded`]: Self::succeeded
/// [`settle_failed`]: Self::settle_failed
#[derive(Debug)]
#[must_use = "settle it after the import: `succeeded` or `settle_failed`"]
pub struct GivenUp<F> {
    number: RawFd,
    keep: F,
    _placing: Placing,
}

impl<F> GivenUp<F> {
    /// The number to give the import: the program's no longer.
    #[must_use]
    pub const fn number(&self) -> RawFd {
        self.number
    }

    /// The import took the number: the duplicate is closed, and the number is the driver's.
    /// Where the driver keeps it open, the number is counted in [`kept`].
    pub fn succeeded<W: World<Os: Os<Fd = F>>>(self, w: &W)
    where
        F: AsDescriptor<W::Os>,
    {
        if matches!(
            w.os().kcmp_file_number(&self.keep, self.number),
            Ok(Ordering::Equal)
        ) {
            KEPT.fetch_add(1, Atomic::Relaxed);
        }
    }

    /// After a failed import, closes the number if the driver left it open, and hands back the
    /// duplicate, the caller's descriptor from here on.
    ///
    /// The number is closed only if `kcmp` says it is still the duplicate's file; if not, the
    /// driver closed it and it may name another file now. Without `kcmp` it is left open.
    ///
    /// # Safety
    ///
    /// The number was handed to one import call, which failed: the driver holds no claim on
    /// it. And the process rule the reserve rests on: no code of the process aims a
    /// descriptor number into the top [`RESERVE`] of the soft `RLIMIT_NOFILE` (`dup2`,
    /// `dup3`, `F_DUPFD` with a floor there) but devlib's own placement, so the number, if
    /// still open, can only be the duplicate's file or the driver's.
    pub unsafe fn settle_failed<W: World<Os: Os<Fd = F>>>(self, w: &W) -> F
    where
        F: AsDescriptor<W::Os>,
    {
        let os = w.os();
        if matches!(
            os.kcmp_file_number(&self.keep, self.number),
            Ok(Ordering::Equal)
        ) {
            // SAFETY: by this function's contract the driver holds no claim on the number;
            // `kcmp` says it is still the duplicate's file, so the driver did not close it,
            // and the placing lock (held) keeps devlib's other imports from it. Adopted, it is
            // closed when dropped, once; a refusal hands it back as an `OwnedFd`, which closes
            // it the same way.
            match unsafe { os.adopt_fd_number(self.number) } {
                Ok(adopted) => drop(adopted),
                Err(back) => drop(back.value),
            }
        }
        self.keep
    }
}

/// Duplicates `fd` (`os.dup_cloexec`) as the kept descriptor, places another duplicate at or
/// above the floor (`os.dup_cloexec_from`) as the number the import takes, and closes `fd`.
///
/// The answer holds the process-wide placing lock until it is consumed: a second `give_up` on
/// the same thread while a [`GivenUp`] lives waits for ever. A child forked while another
/// thread held the lock is refused [`Refused::Forked`] (the holder is read as a pid, which can
/// be wrong across pid reuse or pid namespaces: a grandchild of the holder may inherit a stuck
/// lock its pid does not name, and pid 1 of a new namespace may match a holder outside it).
/// The
/// reserve is the imports' by a process rule [`GivenUp::settle_failed`] states:
/// no other code aims a descriptor number into the top [`RESERVE`].
///
/// # Errors
///
/// `fd` back, untouched, with why ([`Refused`]): no number free in the reserve, or the plain
/// duplicate landed in it (the table below the floor is full), a soft limit too low, a world
/// with no real descriptor, a child forked while the lock was held, or a call's failure.
pub fn give_up<W, D>(w: &W, fd: D) -> Result<GivenUp<FdOf<W>>, (D, Refused)>
where
    W: ShareFds,
    D: AsDescriptor<W::Os> + IntoOwnedFd,
{
    let Some(placing) = Placing::take() else {
        return Err((fd, Refused::Forked));
    };
    let os = w.os();
    let soft = match os.getrlimit(RlimitResource::Nofile) {
        Ok(limit) => limit.soft.unwrap_or(1 << 20).min(1 << 20),
        Err(e) => return Err((fd, e.into())),
    };
    let floor = RawFd::try_from(soft)
        .unwrap_or(1 << 20)
        .saturating_sub(RESERVE);
    if floor < LOWEST_FLOOR {
        return Err((fd, Refused::Limit { soft }));
    }
    let keep = match os.dup_cloexec(&fd) {
        Ok(keep) => keep,
        Err(e) => return Err((fd, e.into())),
    };
    // The plain duplicate takes the lowest free number: at or above the floor, the table
    // below it is full, and the reserve is no longer the imports' alone (condition 1).
    match keep.lend_fd() {
        Ok(lent) if lent.as_raw_fd() >= floor => return Err((fd, Refused::Reserve)),
        Ok(_) => {}
        Err(_) => return Err((fd, Refused::Unsupported)),
    }
    let placed = match os.dup_cloexec_from(&fd, floor) {
        Ok(placed) => placed,
        Err(e) if e.raw_os_error() == Some(EMFILE.get()) => return Err((fd, Refused::Reserve)),
        Err(e) => return Err((fd, e.into())),
    };
    match fd.into_owned_fd() {
        // The caller's own number is closed: only the placed one reaches the import.
        Ok(owned) => drop(owned),
        Err(refused) => return Err((refused.into_inner(), Refused::Unsupported)),
    }
    Ok(GivenUp {
        number: placed.into_raw_fd(),
        keep,
        _placing: placing,
    })
}
