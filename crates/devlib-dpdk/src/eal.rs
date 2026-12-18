//! DPDK's environment, started once in the process, owned and counted: [`Eal`].

use core::ffi::{c_char, c_int};
use core::num::NonZeroUsize;
use core::{fmt, iter, ptr};
use std::collections::BTreeSet;
use std::ffi::CString;
use std::io;
use std::sync::{Mutex, PoisonError};

use devlib::errno::{E2BIG, EINVAL};
use devlib::{Binds, Counted, Creator, EndRefusal, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{Bound, rte_eal_cleanup, rte_eal_init, rte_eal_iova_mode, rte_lcore_count};
use crate::codes::errno;
use crate::error::{CreateError, DestroyError, NotEnded};
use crate::iova::{Maps, ShareError, Unmapper, unmap_all};

/// The started environment an [`Eal`] counts.
struct Started<W: World> {
    cleanup: Bound<W, One<rte_eal_cleanup>>,
    iova_mode: abi::rte_iova_mode,
    lcores: u32,
    /// The container's IOVA maps, one per range.
    maps: Maps,
    /// The numbers of the ports that have an owner ([`Port`](crate::Port)): a second owner of
    /// one is refused. Kept here because a port number is the environment's.
    ports: Mutex<BTreeSet<u16>>,
}

impl<W: World> Undo for Started<W> {
    const WHAT: &str = "DPDK environment";
    type World = W;
    fn world(&self) -> &W {
        self.cleanup.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the last count is going: nothing made in the environment is left (each
        // holds a count), and this process started it.
        let code = unsafe { self.cleanup.always().rte_eal_cleanup() };
        Undone::by_code(code)
    }
}

/// DPDK's environment abstraction layer, started: owned and counted, cleaned up when its last
/// count is dropped.
///
/// The environment is the process's: it starts once (a second [`init`](Self::init) is refused
/// `EALREADY`, after a cleanup too: DPDK never starts it again), and every pool and port of
/// this crate, and SPDK's environment over it (`devlib-spdk`'s `Env::over`), holds a count, so
/// it is cleaned up only after the last of them. `Clone` adds a count. A drop in a process that
/// did not start it (a forked child) calls nothing.
pub struct Eal<W: World> {
    counted: Counted<Started<W>>,
}

impl<W: World> Eal<W> {
    /// Starts the environment with `args`, DPDK's command-line options without the program's
    /// name (`["--in-memory", "--lcores", "0@0"]`); the arguments are kept for the process,
    /// as DPDK wants.
    ///
    /// # Errors
    ///
    /// `rte_eal_init`'s refusal as `rte_errno` has it: `EALREADY` for a second start,
    /// `EINVAL` for an argument it does not take (or one holding a NUL), `ENOMEM`, `EACCES`
    /// and the rest. The arguments come back in the error.
    ///
    /// # Safety
    ///
    /// Standard input is no descriptor the program owns (redirect it from `/dev/null` first):
    /// DPDK writes to it when work is launched on a core that is not enabled.
    #[track_caller]
    pub unsafe fn init<'a, T>(
        lib: &Bound<W, T>,
        args: &'a [&'a str],
    ) -> Result<Self, CreateError<&'a [&'a str]>>
    where
        T: Binds<rte_eal_init>
            + Binds<rte_eal_cleanup>
            + Binds<rte_eal_iova_mode>
            + Binds<rte_lcore_count>,
    {
        let refused = |source| CreateError {
            entry: rte_eal_init::ENTRY,
            spec: args,
            source,
        };
        let mut owned = Vec::with_capacity(args.len() + 1);
        for arg in iter::once("devlib").chain(args.iter().copied()) {
            let arg = CString::new(arg)
                .map_err(|_| refused(io::Error::from_raw_os_error(EINVAL.get())))?;
            owned.push(arg.into_raw());
        }
        owned.push(ptr::null_mut::<c_char>());
        let argc = c_int::try_from(args.len() + 1)
            .map_err(|_| refused(io::Error::from_raw_os_error(E2BIG.get())))?;
        // Kept for the process: DPDK may hold the strings and reorder the array.
        let argv = Vec::leak(owned).as_mut_ptr();
        // SAFETY: `argv` is `argc` C strings ended by a null pointer, which live for the
        // process; standard input is the caller's promise.
        let parsed = unsafe { lib.rte_eal_init(argc, argv) };
        if parsed < 0 {
            return Err(refused(match errno(lib.world()) {
                Ok(code) => io::Error::from_raw_os_error(code),
                Err(unread) => io::Error::other(unread),
            }));
        }
        // SAFETY: it reads the started environment's state.
        let iova_mode = unsafe { lib.rte_eal_iova_mode() };
        // SAFETY: as above.
        let lcores = unsafe { lib.rte_lcore_count() };
        Ok(Self {
            counted: Counted::new(Started {
                cleanup: lib.only::<rte_eal_cleanup>(),
                iova_mode,
                lcores,
                maps: Maps::default(),
                ports: Mutex::default(),
            }),
        })
    }

    /// Cleans the environment up now. It cannot be started again in this process.
    ///
    /// # Errors
    ///
    /// [`NotEnded::Shared`] while a pool, a port, SPDK's environment or a clone holds a count;
    /// [`NotEnded::Forked`] in a process that did not start it; DPDK's refusal. The `Eal` comes
    /// back in the error.
    pub fn cleanup(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|started| {
                // SAFETY: as the undo's: the last count, in the starting process.
                let code = unsafe { started.cleanup.rte_eal_cleanup() };
                if code == 0 {
                    return Ok(());
                }
                Err(match errno(started.cleanup.world()) {
                    Ok(code) => io::Error::from_raw_os_error(code),
                    Err(unread) => io::Error::other(unread),
                })
            })
            .map_err(|(counted, why)| DestroyError {
                owner: Self { counted },
                source: match why {
                    EndRefusal::Shared => NotEnded::Shared,
                    EndRefusal::Forked => NotEnded::Forked,
                    EndRefusal::Failed(e) => NotEnded::Refused(e),
                },
            })
    }

    /// How addresses are given to devices: `PA` (physical: the pages must not move) or `VA`
    /// (virtual, through the IOMMU).
    #[must_use]
    pub fn iova_mode(&self) -> abi::rte_iova_mode {
        self.counted.iova_mode
    }

    /// How many lcores are enabled.
    #[must_use]
    pub fn lcores(&self) -> u32 {
        self.counted.lcores
    }

    /// How many counts are held: this one, its clones, and what is made in it.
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

    /// Claims port `id` for one owner; `false` if another has it.
    pub(crate) fn claim_port(&self, id: u16) -> bool {
        self.counted
            .ports
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id)
    }

    /// Gives port `id` back.
    pub(crate) fn release_port(&self, id: u16) {
        self.counted
            .ports
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }
}

impl<W: World> Eal<W> {
    /// Takes a share of the IOVA map of `len` bytes from `at` in the environment's VFIO
    /// container, which every reach of a range takes before its library maps it: the first
    /// share makes the record, later ones of exactly that range join it. See [`IovaShare`].
    ///
    /// A share that keeps nothing still counts as a reach: while it is held, no kept count of
    /// the range is dropped, so no library unmaps it.
    ///
    /// # Errors
    ///
    /// [`ShareError::Overlaps`] for a range that overlaps a mapped one without being it (a range
    /// is mapped whole, once); [`ShareError::Ending`] for one that meets only ranges whose last
    /// reach is ending them ([`IovaShare::end_alone`]), for a moment; [`ShareError::Closed`]
    /// while the range's record is closed ([`refuse_joins`](Self::refuse_joins));
    /// [`ShareError::Forked`] in a process that
    /// did not start the EAL, before the record is touched.
    pub fn share(&self, at: *const u8, len: NonZeroUsize) -> Result<IovaShare<W>, ShareError> {
        if !self.creator().is_current(self.counted.cleanup.world()) {
            return Err(ShareError::Forked);
        }
        let at = at.addr();
        let key = self.counted.maps.claim(at, len)?;
        Ok(IovaShare {
            eal: self.clone(),
            at,
            len,
            key,
            done: false,
        })
    }

    /// Closes the records of the ranges at `ats` (their first bytes' addresses) to further
    /// reaches, if each has one reach at most, held or with its count left
    /// ([`IovaShare::keep`]): a later share of one is refused [`ShareError::Closed`] until
    /// [`admit_joins`](Self::admit_joins). All of them or none; an address with no record is
    /// passed over.
    ///
    /// For a library that maps and unmaps its ranges by itself, as its devices come and go, and
    /// would take a shared one from its other reach.
    ///
    /// # Errors
    ///
    /// [`ShareError::Shared`], which names the first range with more than one reach, and nothing
    /// changed; [`ShareError::Forked`] in a forked child, where no record is touched.
    pub fn refuse_joins(&self, ats: &[usize]) -> Result<(), ShareError> {
        if !self.creator().is_current(self.counted.cleanup.world()) {
            return Err(ShareError::Forked);
        }
        self.counted.maps.refuse_joins(ats)
    }

    /// Opens the records of the ranges at `ats` to further reaches again; nothing in a forked
    /// child.
    pub fn admit_joins(&self, ats: &[usize]) {
        if self.creator().is_current(self.counted.cleanup.world()) {
            self.counted.maps.admit_joins(ats);
        }
    }
}

/// One reach's share of a range's IOVA map in an [`Eal`]'s VFIO container, from
/// [`Eal::share`].
///
/// The reach maps the range with its library, then leaves a count of its mapping with the
/// share ([`keep`](Self::keep)), so its unmap waits: when the range's last share is released
/// (dropped, or ended by [`end_alone`](Self::end_alone)), every kept count is dropped and the
/// libraries' unmaps run, none before. It holds a count of the `Eal`.
///
/// In a process that did not start the EAL (a forked child) it does nothing: its methods answer
/// as if no other reach were held and keep nothing, and its drop touches no record, whose lock
/// another thread of the parent may have held at the fork.
pub struct IovaShare<W: World> {
    eal: Eal<W>,
    at: usize,
    len: NonZeroUsize,
    key: u64,
    done: bool,
}

impl<W: World> IovaShare<W> {
    /// The range's first byte, as an address.
    #[must_use]
    pub fn at(&self) -> usize {
        self.at
    }

    /// The range's length.
    #[must_use]
    pub fn len(&self) -> NonZeroUsize {
        self.len
    }

    /// Whether this is the process that started the EAL, whose record the share is in.
    fn here(&self) -> bool {
        self.eal
            .creator()
            .is_current(self.eal.counted.cleanup.world())
    }

    /// How many shares of the range are held, this one included; 0 in a forked child.
    #[must_use]
    pub fn sharers(&self) -> usize {
        if !self.here() {
            return 0;
        }
        self.eal.counted.maps.sharers(self.at)
    }

    /// Leaves `kept`, a count of the reach's own mapping, with the range's record: it is
    /// dropped when the range's last share is released, not before. In a forked child it is
    /// forgotten, never dropped: its drop would unmap through the parent's container.
    pub fn keep<K: Unmapper>(&self, kept: K) {
        if !self.here() {
            core::mem::forget(kept);
            return;
        }
        self.eal
            .counted
            .maps
            .keep(self.at, self.key, Box::new(kept));
    }

    /// Ends the range's map through `end` (the reach's own unmap, made while every kept count
    /// is still with the record) if this is the range's only reach, then releases it: the
    /// record goes and every kept count is dropped. While `end` runs a claim of the range is
    /// refused ([`ShareError::Ending`]), so no new reach joins a map that is going.
    ///
    /// In a forked child `end` is not called: the share comes back, with `None`.
    ///
    /// # Errors
    ///
    /// The share back with `None` while another reach holds a share or has its count parked
    /// with the record (that count's unmap would run after `end`'s, out of the order the
    /// record keeps: release the share instead, and the record drops every count in order),
    /// and nothing changed; with
    /// `end`'s error when it failed, the record as it was.
    pub fn end_alone<E>(
        mut self,
        end: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), (Self, Option<E>)> {
        if !self.here() {
            return Err((self, None));
        }
        let maps = &self.eal.counted.maps;
        if maps.close_alone(self.at, self.key).is_err() {
            return Err((self, None));
        }
        if let Err(e) = end() {
            self.eal.counted.maps.reopen(self.at);
            return Err((self, Some(e)));
        }
        let kept = self.eal.counted.maps.remove(self.at);
        self.done = true;
        unmap_all(kept);
        Ok(())
    }
}

impl<W: World> Drop for IovaShare<W> {
    /// Releases the share: the last one drops every kept count, outside the record's lock.
    fn drop(&mut self) {
        if !self.done && self.here() {
            unmap_all(self.eal.counted.maps.release(self.at, self.key));
        }
    }
}

impl<W: World> fmt::Debug for IovaShare<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IovaShare")
            .field("at", &format_args!("{:#x}", self.at))
            .field("len", &self.len)
            .field("sharers", &self.sharers())
            .finish()
    }
}

impl<W: World> Clone for Eal<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Eal<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Eal")
            .field("iova_mode", &self.iova_mode())
            .field("lcores", &self.lcores())
            .field("counts", &self.counts())
            .finish()
    }
}
