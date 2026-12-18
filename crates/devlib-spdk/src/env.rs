//! SPDK's env layer, started once in the process, owned and counted: [`Env`].

use core::fmt;
use core::num::NonZeroUsize;
use std::collections::BTreeSet;
use std::io;
use std::sync::{Mutex, MutexGuard, PoisonError};

use devlib::errno::EALREADY;
use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use devlib_dpdk::{Eal, IovaShare, ShareError};
use worldports::{Call, Loader, World};

use crate::abi;
use crate::catalogue::{
    Bound, spdk_env_dpdk_post_fini, spdk_env_dpdk_post_init, spdk_env_fini, spdk_env_init,
};
use crate::error::{CreateError, DestroyError, ended, forked};
use crate::pcie::{Detach, PcieHold};

/// The loaded copies of SPDK whose env layer was started, by either constructor: SPDK's own
/// check does not cover a start over the EAL after `spdk_env_init`, or the other way round. A
/// copy stays here after its layer ends, because SPDK keeps state behind it.
///
/// A copy is known by the loader that issued it. The process has one dynamic linker, so every
/// world on the real library finds the same copy and the layer starts once in the process; a
/// simulated world's loader issues a copy of its own.
static STARTED: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());

/// The copy of SPDK that world `w` is bound to.
fn copy<W: World>(w: &W) -> u64 {
    let loader = w.loader();
    // A copy linked into the executable is under no soname: it is the loader's own.
    loader
        .in_process(c"libspdk_env_dpdk.so.16.1")
        .map_or_else(|| loader.issuer(), |file| file.issuer())
        .get()
}

/// Records that `copy`'s layer is started; `false` if it was before.
fn claim(copy: u64) -> bool {
    STARTED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(copy)
}

/// Takes the record back, after a start the library refused.
fn release(copy: u64) {
    STARTED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&copy);
}

/// How the env layer was started, and so how it is ended.
enum Start<W: World> {
    /// By `spdk_env_init`, which started the EAL under it: the EAL is SPDK's.
    Own(Bound<W, One<spdk_env_fini>>),
    /// Over the program's own EAL, a count of which it holds.
    Over {
        fini: Bound<W, One<spdk_env_dpdk_post_fini>>,
        eal: Eal<W>,
    },
}

/// The started layer an [`Env`] counts.
struct Started<W: World> {
    start: Start<W>,
    /// Its controllers on the PCI bus, and the ranges registered over the program's EAL. Taken
    /// before the EAL's record of maps, never after it; no detach runs under it.
    pcie: Mutex<PcieHold<Detach<W>>>,
}

impl<W: World> Started<W> {
    fn new(start: Start<W>) -> Self {
        Self {
            start,
            pcie: Mutex::default(),
        }
    }

    fn pcie(&self) -> MutexGuard<'_, PcieHold<Detach<W>>> {
        self.pcie.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The program's own EAL, where the layer runs over one.
    fn eal(&self) -> Option<&Eal<W>> {
        match &self.start {
            Start::Over { eal, .. } => Some(eal),
            Start::Own(_) => None,
        }
    }

    /// Closes the registered `ranges` to other reaches; nothing changed where one is shared.
    fn close(&self, ranges: &[usize]) -> Result<(), ShareError> {
        self.eal().map_or(Ok(()), |eal| eal.refuse_joins(ranges))
    }

    fn open(&self, ranges: &[usize]) {
        if let Some(eal) = self.eal() {
            eal.admit_joins(ranges);
        }
    }
}

impl<W: World> Undo for Started<W> {
    const WHAT: &str = "SPDK environment";
    type World = W;
    fn world(&self) -> &W {
        match &self.start {
            Start::Own(fini) => fini.world(),
            Start::Over { fini, .. } => fini.world(),
        }
    }
    fn undo(&mut self) -> Undone {
        // Every registration held a count of the layer, so no detach should be waiting: one
        // left behind comes before the layer's end.
        let parked = self.pcie().unpark();
        if let Some(detach) = parked {
            detach.run_waited();
        }
        match &self.start {
            // SAFETY: (both) the layer was started this way, its last count is going, and
            // nothing of it is in use: each controller holds a count.
            Start::Own(fini) => unsafe { fini.always().spdk_env_fini() },
            // SAFETY: as above.
            Start::Over { fini, .. } => unsafe { fini.always().spdk_env_dpdk_post_fini() },
        }
        Undone::Done
    }
}

/// SPDK's env layer, started: owned and counted, ended when its last count is dropped.
///
/// It starts once in the process, whichever world asks (each simulated world has a library, and
/// so a layer, of its own), by one of two constructors: [`init`](Self::init), where SPDK
/// starts DPDK's EAL under it, or [`over`](Self::over), over the program's own
/// [`Eal`] (the one `devlib-dpdk`'s pools and ports use), a count of which it holds. Every
/// controller holds a count of it. `Clone` adds a count; a drop in a process that did not start
/// it (a forked child) calls nothing.
pub struct Env<W: World> {
    counted: Counted<Started<W>>,
}

impl<W: World> Env<W> {
    /// Starts the env layer and the EAL under it with `opts`.
    ///
    /// A program that also calls DPDK itself binds its `devlib-dpdk` table before this call: the
    /// start loads files of DPDK's, and a table resolved after it is refused as `Mismatch`.
    ///
    /// # Errors
    ///
    /// `EALREADY` where an env layer was started in this process already, ended or not (no call is
    /// made);
    /// `spdk_env_init`'s refusal, negated: the EAL's own reason, or a bare failure with none.
    /// The options come back in the error.
    ///
    /// # Safety
    ///
    /// `opts` came from `spdk_env_opts_init`, and every string it points at is valid for the
    /// call. No other thread calls the library during the call. Standard input is no
    /// descriptor the program owns: DPDK writes to it when work is launched on a core that is
    /// not enabled. SPDK's EAL is never also started by `devlib-dpdk`'s [`Eal::init`].
    #[track_caller]
    pub unsafe fn init<'a, T>(
        lib: &Bound<W, T>,
        opts: &'a abi::spdk_env_opts,
    ) -> Result<Self, CreateError<&'a abi::spdk_env_opts>>
    where
        T: Binds<spdk_env_init> + Binds<spdk_env_fini>,
    {
        let refused = |source| CreateError {
            entry: spdk_env_init::ENTRY,
            spec: opts,
            source,
        };
        let copy = copy(lib.world());
        if !claim(copy) {
            return Err(refused(io::Error::from_raw_os_error(EALREADY.get())));
        }
        // SAFETY: the caller's contract, and no layer was started before.
        let code = unsafe { lib.spdk_env_init(opts) };
        if code != 0 {
            release(copy);
            return Err(refused(code_error(code)));
        }
        Ok(Self {
            counted: Counted::new(Started::new(Start::Own(lib.only::<spdk_env_fini>()))),
        })
    }

    /// Starts the env layer over `eal`, holding a count of it: SPDK's commands then use the
    /// EAL's memory and its IOVA map, one map for SPDK and DPDK.
    ///
    /// # Errors
    ///
    /// `EALREADY` where an env layer was started in this process already, ended or not, `EPERM` in a process
    /// that did not start the EAL (a forked child), and no call is made;
    /// `spdk_env_dpdk_post_init`'s refusal: a bare failure over an EAL with no huge pages,
    /// which only [`init`](Self::init) can start the layer without.
    #[track_caller]
    pub fn over<'e, T>(lib: &Bound<W, T>, eal: &'e Eal<W>) -> Result<Self, CreateError<&'e Eal<W>>>
    where
        T: Binds<spdk_env_dpdk_post_init> + Binds<spdk_env_dpdk_post_fini>,
    {
        let refused = |source| CreateError {
            entry: spdk_env_dpdk_post_init::ENTRY,
            spec: eal,
            source,
        };
        let Some(creator) = Creator::over(lib.world(), [eal.creator()]) else {
            return Err(refused(forked()));
        };
        let copy = copy(lib.world());
        if !claim(copy) {
            return Err(refused(io::Error::from_raw_os_error(EALREADY.get())));
        }
        // SAFETY: the EAL is started by this process (`eal` holds it), and no env layer was
        // started before.
        let code = unsafe { lib.spdk_env_dpdk_post_init(false) };
        if code != 0 {
            release(copy);
            return Err(refused(code_error(code)));
        }
        Ok(Self {
            counted: Counted::with_creator(
                Started::new(Start::Over {
                    fini: lib.only::<spdk_env_dpdk_post_fini>(),
                    eal: eal.clone(),
                }),
                creator,
            ),
        })
    }

    /// Ends the layer now. It is not started again in this process: SPDK's own state stays
    /// behind it.
    ///
    /// # Errors
    ///
    /// `EBUSY` while a controller or a clone holds a count, `EPERM` in a process that did not
    /// start it; no call is made. The `Env` comes back in the error.
    pub fn fini(self) -> Result<(), DestroyError<Self>> {
        let entry = match &self.counted.start {
            Start::Own(_) => spdk_env_fini::ENTRY,
            Start::Over { .. } => spdk_env_dpdk_post_fini::ENTRY,
        };
        self.counted
            .end(|started| {
                started.undo();
                Ok::<(), io::Error>(())
            })
            .map_err(|(counted, why)| ended(entry, Self { counted }, why))
    }

    /// The program's own EAL the layer runs over ([`over`](Self::over)), whose VFIO container
    /// its registrations map into; `None` when SPDK started the EAL itself.
    #[must_use]
    pub fn eal(&self) -> Option<&Eal<W>> {
        self.counted.eal()
    }

    /// Whether the layer runs over the program's own EAL ([`over`](Self::over)).
    #[must_use]
    pub fn is_over_eal(&self) -> bool {
        matches!(self.counted.start, Start::Over { .. })
    }

    /// How many counts are held: this one, its clones, and the controllers attached in it.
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

    /// A controller on the PCI bus is about to be attached: refused, and nothing changed, where
    /// it would be SPDK's first and a registered range is shared
    /// ([`ShareError::Shared`] names it).
    pub(crate) fn pcie_arrives(&self) -> Result<Arrival<'_, W>, ShareError> {
        self.counted
            .pcie()
            .arrives(|ranges| self.counted.close(ranges))?;
        Ok(Arrival {
            env: self,
            attached: false,
        })
    }

    /// A controller on the PCI bus is about to be detached by its owner: refused, and nothing
    /// changed, where SPDK's unmap at its last device's removal would take a shared range from
    /// its other reach. Otherwise [`pcie_left`](Self::pcie_left) or
    /// [`pcie_stayed`](Self::pcie_stayed) is owed.
    pub(crate) fn pcie_leaves(&self) -> Result<(), ShareError> {
        self.counted
            .pcie()
            .leaves(|ranges| self.counted.close(ranges))
    }

    /// A detach is over.
    pub(crate) fn pcie_left(&self) {
        self.counted.pcie().left(|ranges| self.counted.open(ranges));
    }

    /// A detach failed, and the controller is its owner's still.
    pub(crate) fn pcie_stayed(&self) {
        let waited = self
            .counted
            .pcie()
            .stayed(|ranges| self.counted.open(ranges));
        self.run_waited(waited);
    }

    /// Detaches a controller on the PCI bus that no one holds; or leaves it attached, until the
    /// shared ranges' registrations end.
    pub(crate) fn pcie_dropped(&self, detach: Detach<W>) -> Undone {
        let now = self
            .counted
            .pcie()
            .dropped(detach, |ranges| self.counted.close(ranges));
        let Some(detach) = now else {
            return Undone::Done;
        };
        let undone = detach.run();
        self.pcie_left();
        undone
    }

    /// Runs a detach that waited and the count gave back, outside its lock.
    fn run_waited(&self, detach: Option<Detach<W>>) {
        if let Some(detach) = detach {
            detach.run_waited();
            self.pcie_left();
        }
    }

    /// A share of a range to be registered, in the program's own EAL; `None` where SPDK started
    /// the EAL. While the registered ranges are closed, so is this one, which is then refused
    /// where it has another reach. [`range_ended`](Self::range_ended) is owed for each share
    /// given.
    pub(crate) fn share(
        &self,
        at: *const u8,
        len: NonZeroUsize,
    ) -> Result<Option<IovaShare<W>>, ShareError> {
        let Some(eal) = self.counted.eal() else {
            return Ok(None);
        };
        let mut pcie = self.counted.pcie();
        let share = eal.share(at, len)?;
        let closed = if pcie.registered(at.addr()) {
            self.counted.close(&[at.addr()])
        } else {
            Ok(())
        };
        drop(pcie);
        if let Err(refused) = closed {
            // Dropped outside the lock: the release may drop a registration's count.
            drop(share);
            self.range_ended(at.addr());
            return Err(refused);
        }
        Ok(Some(share))
    }

    /// A registration of the range at `at`, shared by [`share`](Self::share), is over. Runs a
    /// controller's detach that waited for it, and waits for its shutdown.
    pub(crate) fn range_ended(&self, at: usize) {
        let waited = self
            .counted
            .pcie()
            .ended(at, |ranges| self.counted.close(ranges));
        self.run_waited(waited);
    }
}

/// An attach under way on the PCI bus ([`Env::pcie_arrives`]): its drop says how it ended.
pub(crate) struct Arrival<'e, W: World> {
    env: &'e Env<W>,
    attached: bool,
}

impl<W: World> Arrival<'_, W> {
    /// The controller is attached. Runs a detach that waited, being the last one's.
    pub(crate) fn attached(mut self) {
        self.attached = true;
    }
}

impl<W: World> Drop for Arrival<'_, W> {
    fn drop(&mut self) {
        let layer = &self.env.counted;
        let waited = layer
            .pcie()
            .arrived(self.attached, |ranges| layer.open(ranges));
        self.env.run_waited(waited);
    }
}

/// A start's answer as an error: a negated `errno`, or a bare -1 with no reason.
fn code_error(code: i32) -> io::Error {
    if code == -1 {
        io::Error::other("the env layer gave no reason; its log has the words")
    } else {
        io::Error::from_raw_os_error(code.saturating_neg())
    }
}

impl<W: World> Clone for Env<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Env<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Env")
            .field("over_eal", &self.is_over_eal())
            .field("counts", &self.counts())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use core::ffi::{CStr, c_int, c_void};
    use core::ptr::NonNull;
    use std::sync::atomic::{AtomicU32, Ordering};

    use devlib::test_util::{TableLoader, Watch};
    use devlib_dpdk::ShareError;
    use worldports::{LoadFlags, Loader};
    use worldports_host::{observed, parts};

    use super::{Env, claim, copy, release};
    use crate::abi;
    use crate::catalogue::spdk_nvme_detach;
    use crate::pcie::Detach;

    /// SPDK's files and those they need, each with the function it is known by.
    const FILES: [(&CStr, &CStr); 19] = [
        (c"libspdk_env_dpdk.so.16.1", c"spdk_env_init"),
        (c"libspdk_nvme.so.17.0", c"spdk_nvme_connect"),
        (c"libspdk_thread.so.12.0", c"spdk_thread_poll"),
        (c"libspdk_init.so.7.0", c"spdk_subsystem_init"),
        (c"libspdk_rpc.so.8.0", c"spdk_rpc_set_state"),
        (c"libspdk_bdev.so.19.0", c"spdk_bdev_open_ext"),
        (c"libspdk_dma.so.6.0", c"spdk_memory_domain_create"),
        (c"librte_eal.so.26", c"unused"),
        (c"librte_mempool.so.26", c"unused"),
        (c"librte_ring.so.26", c"unused"),
        (c"librte_bus_pci.so.26", c"unused"),
        (c"libcrypto.so.3", c"unused"),
        (c"libssl.so.3", c"unused"),
        (c"libspdk_sock_posix.so.7.0", c"unused"),
        (c"libspdk_event_bdev.so.7.0", c"unused"),
        (c"libspdk_bdev_malloc.so.7.0", c"unused"),
        (c"libspdk_bdev_null.so.7.0", c"unused"),
        (c"libspdk_bdev_aio.so.7.0", c"unused"),
        (c"libspdk_bdev_nvme.so.8.0", c"unused"),
    ];

    /// An address of each file's own, for a witness that is only looked up.
    static NEVER_CALLED: [u8; FILES.len()] = [0; FILES.len()];

    #[devlib::table(library = crate::Spdk)]
    struct Lib {
        spdk_env_init: _,
        spdk_env_fini: _,
        spdk_nvme_detach: _,
    }

    unsafe extern "C" fn starts(_: *const abi::spdk_env_opts) -> c_int {
        0
    }

    extern "C" fn ends() {}

    static DETACHES: AtomicU32 = AtomicU32::new(0);

    /// `-ENOMEM`, the one failure SPDK's detach has.
    unsafe extern "C" fn fails_to_detach(_: *mut abi::spdk_nvme_ctrlr) -> c_int {
        DETACHES.fetch_add(1, Ordering::Relaxed);
        -12
    }

    /// A detach that had to wait has no owner left to hand its failure to, wherever it is run
    /// in the end: each failure is reported to the world as a leaked controller.
    #[test]
    #[cfg_attr(miri, ignore = "the loader keeps its functions as bare addresses")]
    fn a_detach_that_waited_and_failed_is_reported() {
        let mut loader = TableLoader::new();
        for (index, (file, witness)) in FILES.into_iter().enumerate() {
            let exports: &[(&CStr, *const c_void)] = match index {
                0 => &[
                    (witness, starts as *const c_void),
                    (c"spdk_env_fini", ends as *const c_void),
                ],
                1 => &[
                    (witness, (&raw const NEVER_CALLED[1]).cast()),
                    (c"spdk_nvme_detach", fails_to_detach as *const c_void),
                ],
                _ => &[(witness, (&raw const NEVER_CALLED[index]).cast())],
            };
            // SAFETY: the three functions called have the signatures of their names; the other
            // witnesses are looked up and never called.
            loader = unsafe { loader.library(file, exports) };
        }
        // This loader opens no set of files, so they are in the process before SPDK is bound.
        for (file, _) in FILES {
            #[expect(clippy::disallowed_methods, reason = "a loader of this test's own")]
            // SAFETY: a table of functions has no initialiser to run.
            unsafe { loader.open(file, LoadFlags::NOW) }.expect("it was added");
        }
        let watch = Watch::families(&["os"]);
        let w = observed! { observer: watch.clone(), loader: loader };
        let lib = Lib::resolve(&w).expect("a table of functions");
        let opts = abi::spdk_env_opts::sized();
        // SAFETY: the start reads no options, and no other thread calls this library.
        let env = unsafe { Env::init(&lib, &opts) };
        let env = env.map_err(|e| e.into_parts().1).expect("it starts");
        let detach = || Detach {
            raw: NonNull::dangling(),
            detach: lib.only::<spdk_nvme_detach>(),
        };
        // The last controller, dropped while a registered range is shared.
        let park = || {
            let shared = ShareError::Closed { at: 0, len: 1 };
            let now = env
                .counted
                .pcie()
                .dropped(detach(), |_| Err::<(), _>(shared));
            assert!(now.is_none(), "it waits");
        };
        let attach = || env.pcie_arrives().expect("no range is shared").attached();
        let told = || {
            let detaches = DETACHES.load(Ordering::Relaxed);
            (detaches, watch.of("os.report_leak").entered)
        };

        attach();
        park();
        assert_eq!(told(), (0, 0));
        env.range_ended(0);
        assert_eq!(told(), (1, 1), "at the shared range's end");

        attach();
        park();
        attach();
        assert_eq!(told(), (2, 2), "once another controller is attached");

        park();
        drop(env);
        assert_eq!(told(), (3, 3), "at the layer's end");
    }

    /// Two simulated worlds have a copy each, and each copy's layer starts once.
    #[test]
    fn a_start_is_recorded_for_the_copy_the_world_is_bound_to() {
        let here = copy(&parts! { loader: TableLoader::new() });
        let there = copy(&parts! { loader: TableLoader::new() });
        assert_ne!(here, there);
        assert!(claim(here) && claim(there), "one world's start is its own");
        assert!(!claim(here) && !claim(there), "a second start in either");
        release(here);
        assert!(claim(here), "free after a start the library refused");
        assert!(!claim(there), "and only there");
    }
}
