//! A semaphore another library exported, imported into CUDA: [`ExternalSemaphore`], which a
//! stream signals and waits on.
//!
//! The import is Vulkan's opaque descriptor (`cuImportExternalSemaphore`): of a binary
//! semaphore, or of a timeline semaphore (`TIMELINE_SEMAPHORE_FD`). As with memory, the driver
//! owns the descriptor on success, and a failure may have closed it, so it is handed over
//! through `devlib::handover` and comes back open.
//!
//! A timeline takes whatever value a signal names: the driver signals a value below the
//! semaphore's current one without an error (measured on the A1000), and the timeline then
//! stays where it was. That each signaller signals only rising values is the caller's to keep.

use core::fmt;
use core::ptr;

use devlib::handover::give_up;
use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, FdOf, OpaqueFd, ShareFds, World};

use crate::abi;
use crate::catalogue::{
    Bound, cuDestroyExternalSemaphore, cuImportExternalSemaphore, cuSignalExternalSemaphoresAsync,
    cuWaitExternalSemaphoresAsync,
};
use crate::context::Context;
use crate::error::{CallError, CreateError, CreateRefusal, DestroyError, check};

/// What [`ExternalSemaphore::import_opaque_fd`] imports.
#[derive(Debug)]
pub struct SemaphoreSpec<F> {
    /// The descriptor: another library's opaque semaphore export.
    pub fd: OpaqueFd<F>,
    /// Whether it is a timeline semaphore, whose signals and waits name a value; else a
    /// binary one.
    pub timeline: bool,
}

/// The import an [`ExternalSemaphore`] counts.
struct Imported<W: World> {
    raw: abi::CUexternalSemaphore,
    timeline: bool,
    _context: Context<W>,
    destroy: Bound<W, One<cuDestroyExternalSemaphore>>,
}

// SAFETY: the driver's handles may be used from any thread; `Imported` is reached only through
// its `Counted`, which shares it read-only and undoes it once.
unsafe impl<W: World> Send for Imported<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Imported<W> {}

impl<W: World> Undo for Imported<W> {
    const WHAT: &str = "CUexternalSemaphore";
    type World = W;
    fn world(&self) -> &W {
        self.destroy.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the import is live and its last count is going; no signal or wait queued on
        // it is outstanding (`signal`'s and `wait`'s contracts hold a count until theirs ran).
        let code = unsafe { self.destroy.always().cuDestroyExternalSemaphore(self.raw) };
        Undone::by_code(code.0)
    }
}

/// Another library's semaphore imported into a context, owned and counted.
///
/// Destroyed (`cuDestroyExternalSemaphore`) when its last count is dropped. It holds a count
/// of its [`Context`].
pub struct ExternalSemaphore<W: World> {
    counted: Counted<Imported<W>>,
}

impl<W: World> Clone for ExternalSemaphore<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> ExternalSemaphore<W> {
    /// Imports an opaque semaphore descriptor into `context` (`cuImportExternalSemaphore`).
    /// The driver takes the descriptor on success; on a failure it comes back open in the
    /// error, whatever the driver did with the number it was given.
    ///
    /// # Errors
    ///
    /// The spec back, with: `NOT_PERMITTED` in a process that did not retain the context, no
    /// call made; `Unhanded` where the world would not duplicate or give up the descriptor;
    /// the driver's refusal (`UNKNOWN` for a descriptor of another kind, observed).
    ///
    /// # Safety
    ///
    /// The descriptor names nothing the process can check: it is an opaque semaphore export
    /// of the context's device (Vulkan's `VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_OPAQUE_FD_BIT`),
    /// of a timeline semaphore exactly when `spec.timeline` says so.
    ///
    /// The descriptor table's room, as
    /// [`ExternalMemory::import_opaque_fd`](crate::ExternalMemory::import_opaque_fd).
    pub unsafe fn import_opaque_fd<T>(
        lib: &Bound<W, T>,
        context: &Context<W>,
        spec: SemaphoreSpec<FdOf<W>>,
    ) -> Result<Self, CreateError<SemaphoreSpec<FdOf<W>>>>
    where
        W: ShareFds,
        T: Binds<cuImportExternalSemaphore> + Binds<cuDestroyExternalSemaphore>,
    {
        let entry = cuImportExternalSemaphore::ENTRY;
        let refuse = |spec, source| {
            Err(CreateError {
                entry: cuImportExternalSemaphore::ENTRY,
                spec,
                source,
            })
        };
        let Some(creator) = Creator::over(lib.world(), [context.creator()]) else {
            let forked = CallError {
                entry,
                code: abi::CUresult::NOT_PERMITTED,
            };
            return refuse(spec, forked.into());
        };
        let current = match context.current() {
            Ok(current) => current,
            Err(e) => return refuse(spec, e.into()),
        };
        let SemaphoreSpec { fd, timeline } = spec;
        let given = match give_up(lib.world(), fd) {
            Ok(given) => given,
            Err((fd, e)) => {
                return refuse(SemaphoreSpec { fd, timeline }, CreateRefusal::Unhanded(e));
            }
        };
        let desc = abi::CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC {
            r#type: if timeline {
                abi::CUexternalSemaphoreHandleType::TIMELINE_SEMAPHORE_FD
            } else {
                abi::CUexternalSemaphoreHandleType::OPAQUE_FD
            },
            handle: abi::CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC_handle { fd: given.number() },
            ..Default::default()
        };
        let mut raw = ptr::null_mut();
        // SAFETY: the caller's contract for the descriptor; the number is the program's to
        // give; `raw` is valid for the write, and the import destroyed once, by the undo.
        let code = unsafe { lib.cuImportExternalSemaphore(&raw mut raw, &raw const desc) };
        drop(current);
        if let Err(e) = check(entry, code) {
            // SAFETY: the number was handed to this one import, which failed.
            let keep = unsafe { given.settle_failed(lib.world()) };
            let spec = SemaphoreSpec {
                fd: OpaqueFd::new(keep),
                timeline,
            };
            return refuse(spec, e.into());
        }
        given.succeeded(lib.world());
        Ok(Self {
            counted: Counted::with_creator(
                Imported {
                    raw,
                    timeline,
                    _context: context.clone(),
                    destroy: lib.only::<cuDestroyExternalSemaphore>(),
                },
                creator,
            ),
        })
    }

    /// Queues a signal of the semaphore on `stream`, after the work queued before it
    /// (`cuSignalExternalSemaphoresAsync`): of `value` for a timeline; a binary semaphore
    /// takes no value, and `value` must be 0.
    ///
    /// # Errors
    ///
    /// `INVALID_VALUE` for a value given to a binary semaphore, before any call; the driver's
    /// refusal, or the error of earlier work.
    ///
    /// # Safety
    ///
    /// `stream` is live and of the semaphore's context, which is current, in the process that
    /// imported the semaphore. For a timeline, `value` is above every value signalled before:
    /// the driver takes a lower one without an error, and a waiter for it may never wake. A
    /// count of this semaphore (this value or a clone) is held until the queued signal has run
    /// (the stream synchronised past it): the driver must not destroy a semaphore with a
    /// signal or wait outstanding, and the last count's drop destroys it.
    #[track_caller]
    pub unsafe fn signal<T>(
        &self,
        lib: &Bound<W, T>,
        stream: abi::CUstream,
        value: u64,
    ) -> Result<(), CallError>
    where
        T: Binds<cuSignalExternalSemaphoresAsync>,
    {
        let entry = cuSignalExternalSemaphoresAsync::ENTRY;
        self.valued(entry, value)?;
        let mut params = abi::CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS::default();
        params.params.fence.value = value;
        let raw = self.counted.raw;
        // SAFETY: one live semaphore and one set of parameters, each valid for the read; the
        // stream by the caller's contract.
        let code = unsafe {
            lib.cuSignalExternalSemaphoresAsync(&raw const raw, &raw const params, 1, stream)
        };
        check(entry, code)
    }

    /// Queues a wait on `stream`: the work queued after it holds until the semaphore is
    /// signalled, to at least `value` for a timeline (`cuWaitExternalSemaphoresAsync`). A
    /// binary semaphore takes one wait per signal (the wait resets it to unsignalled): a second
    /// wait on one signal holds its stream for good.
    ///
    /// # Errors
    ///
    /// As [`signal`](Self::signal).
    ///
    /// # Safety
    ///
    /// As [`signal`](Self::signal), but for the value, which any signaller may reach: `stream`
    /// is live, of the semaphore's context, current, in the importing process; and a count of
    /// this semaphore is held until the queued wait has run (the stream synchronised past it).
    #[track_caller]
    pub unsafe fn wait<T>(
        &self,
        lib: &Bound<W, T>,
        stream: abi::CUstream,
        value: u64,
    ) -> Result<(), CallError>
    where
        T: Binds<cuWaitExternalSemaphoresAsync>,
    {
        let entry = cuWaitExternalSemaphoresAsync::ENTRY;
        self.valued(entry, value)?;
        let mut params = abi::CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS::default();
        params.params.fence.value = value;
        let raw = self.counted.raw;
        // SAFETY: as `signal`.
        let code = unsafe {
            lib.cuWaitExternalSemaphoresAsync(&raw const raw, &raw const params, 1, stream)
        };
        check(entry, code)
    }

    /// Refuses a value given to a binary semaphore.
    fn valued(&self, entry: &'static str, value: u64) -> Result<(), CallError> {
        if self.counted.timeline || value == 0 {
            Ok(())
        } else {
            Err(CallError {
                entry,
                code: abi::CUresult::INVALID_VALUE,
            })
        }
    }

    /// Whether it is a timeline semaphore.
    #[must_use]
    pub fn is_timeline(&self) -> bool {
        self.counted.timeline
    }

    /// The import as the driver names it.
    #[must_use]
    pub fn as_raw(&self) -> abi::CUexternalSemaphore {
        self.counted.raw
    }

    /// How many counts are held, this one included.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// The process that imported it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// Destroys the import now, if this is its last count. No signal or wait queued on it is
    /// then outstanding: theirs hold a count until they have run.
    ///
    /// # Errors
    ///
    /// The import back: `Shared` while a clone holds a count, `Forked` in a process that did
    /// not import it, or the driver's refusal.
    pub fn destroy(self) -> Result<(), DestroyError<Self>> {
        self.counted
            .end(|imported| {
                // SAFETY: as the undo: the last count.
                let code = unsafe { imported.destroy.cuDestroyExternalSemaphore(imported.raw) };
                check(cuDestroyExternalSemaphore::ENTRY, code)
            })
            .map_err(|(counted, why)| DestroyError::of(why, counted, |counted| Self { counted }))
    }
}

impl<W: World> fmt::Debug for ExternalSemaphore<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExternalSemaphore")
            .field("timeline", &self.is_timeline())
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}
