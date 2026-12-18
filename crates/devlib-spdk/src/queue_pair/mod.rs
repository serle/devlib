//! An I/O queue pair, owned: [`QueuePair`], declared by a [`QueuePairSpec`]. What it lends
//! the device it keeps in the custody table it owns ([`Leases`]), and its completions reach
//! the program in the shape its type says: [`Inline`] in `inline.rs`, [`Polled`] in
//! `polled.rs`.

mod drain;
mod ext;
mod inline;
mod judge;
mod polled;

use core::fmt;
use core::marker::PhantomData;
use core::mem::{ManuallyDrop, size_of};
use core::ptr::{self, NonNull};

use devlib::lease::{Completes, Delivery, Door, Inline, Leases, Ledger, Polled};
use devlib::{Binds, Creator, One};
use worldports::{Call, World};

pub use self::drain::{Answered, DrainRows, Drained};
pub use self::inline::Within;
pub use self::judge::Completion;
use self::judge::{Core, CoreBox};
use crate::abi;
use crate::catalogue::{Bound, spdk_nvme_ctrlr_alloc_io_qpair, spdk_nvme_ctrlr_free_io_qpair};
use crate::controller::Controller;
use crate::error::{CreateError, forked, in_handler, spent, unexplained};

/// A queue pair, declared: its controller, and its options.
pub struct QueuePairSpec<'c, 'a, W: World> {
    /// The controller the pair is made on, a count of which it holds for as long as it lives.
    pub controller: &'c Controller<W>,
    /// Its options, as `spdk_nvme_ctrlr_get_default_io_qpair_opts` filled them and the
    /// caller changed them; `None` for the controller's defaults.
    pub opts: Option<&'a abi::spdk_nvme_io_qpair_opts>,
}

impl<W: World> Clone for QueuePairSpec<'_, '_, W> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<W: World> Copy for QueuePairSpec<'_, '_, W> {}

impl<W: World> fmt::Debug for QueuePairSpec<'_, '_, W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QueuePairSpec")
            .field("controller", &self.controller)
            .field("opts", &self.opts.is_some())
            .finish()
    }
}

/// An I/O queue pair, owned: it is freed when dropped.
///
/// `T` is what a submit lends the device (a [`Dma`](crate::Dma), or one with the program's
/// own word beside it), `N` how many may be out at once, and `D` **when the program's code
/// runs for a completion**:
///
/// | `D` | A completion reaches the program | Made by |
/// |---|---|---|
/// | [`Inline<H>`] | as a call of the handler `H`, inside the call of the driver's that found it | [`new`](Self::new): it is the driver's own shape, and costs nothing over a C callback |
/// | [`Polled`] | as a value from [`next`](Self::next); no code of the program's runs inside the driver | [`into_polled`](Self::into_polled), asked for by name |
///
/// **A submit lends.** `read`, `write` and `flush` take the value itself. From then until its
/// completion the value is in the pair's lease table, where nothing can reach it; the
/// completion hands it back, once, with how the command ended. A refused submit hands it
/// back in its error.
///
/// **The driver runs a pair's callbacks in more calls than its poll.** After a controller
/// reset or a transport failure it ends the commands that were out wherever it next looks at
/// the pair: a poll, a submit, a reconnect, the free. Each of those is a method that takes
/// the pair by `&mut` and, on an inline pair, the handler: so nothing a handler can reach
/// owns the pair, and no handler can drop it. A free made inside a callback that a submit is
/// running is the fault this closes: on a drive the pair is freed under the driver, and over
/// TCP the free never returns.
///
/// ```compile_fail,E0505
/// use devlib::Binds;
/// use devlib::lease::Inline;
/// use devlib_spdk::{Bound, Completion, Dma, QueuePair, Within};
/// use devlib_spdk::spdk_nvme_qpair_process_completions as Poll;
/// fn dropped_while_polled<W, L, H>(
///     lib: &Bound<W, L>,
///     mut pair: QueuePair<W, Dma<W>, Inline<H>, 8>,
///     handler: &mut H,
/// ) where
///     W: worldports::World,
///     L: Binds<Poll>,
///     H: FnMut(Dma<W>, Completion, &mut Within<'_, W, Dma<W>, 8>),
/// {
///     let polled = &mut pair;
///     drop(pair); // refused: the poll below still borrows it
///     // SAFETY: never compiled.
///     unsafe { polled.poll(lib, 0, handler) };
/// }
/// ```
///
/// A pair kept where a handler can reach it (a `RefCell`, a `Cell<Option<_>>`) is held by
/// the same borrow: the holder is borrowed for the length of the call, so the handler finds
/// it refused. A handler that submits again does so through the [`Within`] it is given.
///
/// | At the drop | What happens |
/// |---|---|
/// | in the process that made it | `spdk_nvme_ctrlr_free_io_qpair`, told to the world and always made: the driver ends every command still out as "aborted, queue deleted"; no handler runs, each lent value is dropped, and the ledger counts it `abandoned`. Over RDMA it then waits for the connection to close. [`close`](Self::close) is the same with the handler, which is given each one |
/// | in a forked child | nothing; what was lent is dropped |
///
/// One thread uses a pair, so it is neither `Send` nor `Sync`:
///
/// ```compile_fail,E0277
/// use devlib::lease::Polled;
/// fn sent<W: worldports::World + Send + Sync + 'static>(
///     pair: devlib_spdk::QueuePair<W, u32, Polled, 8>,
/// ) {
///     std::thread::spawn(move || drop(pair));
/// }
/// ```
///
/// # A far end that stops answering, over RDMA
///
/// Over RDMA a pair's own poll does not learn that the far end is gone: the end of a
/// connection is an event of the controller, which only the admin poll
/// (`spdk_nvme_ctrlr_process_admin_completions`) reads. And SPDK 26.01 has a fault there
/// (its issue 3830), on any RDMA card: **a poll of an I/O pair that reaps a failed work
/// completion** (the card giving up on a command because the far end no longer
/// acknowledges) disconnects the pair at once, frees the pair's request and response
/// arrays, and then goes on reading them. The process may crash.
///
/// | | |
/// |---|---|
/// | safe | polling the admin queue; freeing the pair (this type's drop) and detaching the controller, neither of which polls an I/O pair's completions; any poll over TCP or of a drive |
/// | safe | a poll of the pair after the admin poll has failed the controller: it answers `-ENXIO` before it reaches the transport. It is also useless: free the pair |
/// | not safe | a poll of the pair, over RDMA, between the moment the far end goes silent and the admin poll that notices. Not submitting does not help a command that was already out |
///
/// So, over RDMA: poll the admin queue **before** the pair, every time, and after an admin
/// poll below 0 never poll the pair again. `poll_after_admin` is that order as one call. It
/// narrows the window to the time between its two polls and does not close it: the card may
/// give up on a command just then. Nothing in this crate can close it, since the fault is
/// inside the driver's poll.
///
/// Neither `Copy` nor `Clone`: one value, one pair.
pub struct QueuePair<W: World, T, D: Delivery, const N: usize> {
    raw: NonNull<abi::spdk_nvme_qpair>,
    /// What the trampolines reach through the door's handle: boxed, so its address holds.
    /// Dropped by the pair's drop, or kept for good where the free was refused.
    core: ManuallyDrop<CoreBox>,
    door: Door<T, N, Completion>,
    free: Bound<W, One<spdk_nvme_ctrlr_free_io_qpair>>,
    creator: Creator,
    /// The pair's count: given back by the pair's drop, or kept for good with the core.
    controller: ManuallyDrop<Controller<W>>,
    shape: PhantomData<D>,
}

impl<W: World, T, D: Delivery, const N: usize> QueuePair<W, T, D, N> {
    /// Makes the pair the driver's part of both shapes shares.
    ///
    /// # Safety
    ///
    /// As [`new`](QueuePair::new)'s.
    #[track_caller]
    unsafe fn alloc<'c, 'a, L>(
        lib: &Bound<W, L>,
        spec: QueuePairSpec<'c, 'a, W>,
        store: Leases<T, N, Completion>,
    ) -> Result<Self, CreateError<QueuePairSpec<'c, 'a, W>>>
    where
        L: Binds<spdk_nvme_ctrlr_alloc_io_qpair> + Binds<spdk_nvme_ctrlr_free_io_qpair>,
    {
        let Some(creator) = Creator::over(lib.world(), [spec.controller.creator()]) else {
            return Err(CreateError {
                entry: spdk_nvme_ctrlr_alloc_io_qpair::ENTRY,
                spec,
                source: forked(),
            });
        };
        // The owner's rule: no pair is made inside a handler of a pair of the controller, a
        // callback under its admin queue, or its reset.
        if spec.controller.resets().refuses(None) {
            return Err(CreateError {
                entry: spdk_nvme_ctrlr_alloc_io_qpair::ENTRY,
                spec,
                source: in_handler(),
            });
        }
        let (opts, size) = spec.opts.map_or((ptr::null(), 0), |opts| {
            (
                ptr::from_ref(opts),
                size_of::<abi::spdk_nvme_io_qpair_opts>(),
            )
        });
        // On the PCI bus the allocation sends Create CQ and Create SQ: the admin queue, so no
        // reset runs meanwhile.
        let queue = spec.controller.admin();
        // SAFETY: the controller is attached: the spec borrows its owner, and the pair keeps a
        // count. The options are valid for the call, and the driver copies what it keeps.
        let raw =
            unsafe { lib.spdk_nvme_ctrlr_alloc_io_qpair(spec.controller.as_ptr(), opts, size) };
        drop(queue);
        let Some(raw) = NonNull::new(raw) else {
            return Err(CreateError {
                entry: spdk_nvme_ctrlr_alloc_io_qpair::ENTRY,
                spec,
                source: unexplained(),
            });
        };
        let core = CoreBox::new(Core::new(
            raw,
            spec.controller.resets(),
            N,
            spec.controller.is_pcie(),
        ));
        let door = Door::new(store);
        door.set_handle(core.handle());
        Ok(Self {
            raw,
            core: ManuallyDrop::new(core),
            door,
            free: lib.only::<spdk_nvme_ctrlr_free_io_qpair>(),
            creator,
            controller: ManuallyDrop::new(spec.controller.clone()),
            shape: PhantomData,
        })
    }

    /// How many leases are with the device.
    #[must_use]
    pub fn outstanding(&self) -> u32 {
        self.door.outstanding()
    }

    /// What became of every lease so far: a test asserts it at its end.
    #[must_use]
    pub fn ledger(&self) -> Ledger {
        self.door.ledger()
    }

    /// The pair's controller.
    #[must_use]
    pub fn controller(&self) -> &Controller<W> {
        &self.controller
    }

    /// The raw pair, never null: for the calls that run no callback (the pair's failure
    /// reason, its count of commands out), and for a program that submits with the rows
    /// themselves and its own `extern "C"` callbacks. Such a command is no lease of this
    /// pair: its memory and its callback are the program's to keep sound, and its callback
    /// does not free the pair. Never pass the pointer to `spdk_nvme_ctrlr_free_io_qpair`, and
    /// never poll or reconnect with it while a lease is out: those are this type's methods,
    /// which have the handler.
    #[must_use]
    pub const fn as_ptr(&self) -> *mut abi::spdk_nvme_qpair {
        self.raw.as_ptr()
    }

    /// Moves the pair to another shape: the same driver pair, the same leases.
    fn reshaped<E: Delivery>(self) -> QueuePair<W, T, E, N> {
        let this = ManuallyDrop::new(self);
        // SAFETY: `this` is never used or dropped again, so each field is moved out once.
        let door = unsafe { ptr::read(&raw const this.door) };
        // SAFETY: as the door's.
        let free = unsafe { ptr::read(&raw const this.free) };
        // SAFETY: as the door's.
        let controller = unsafe { ptr::read(&raw const this.controller) };
        // SAFETY: as the door's.
        let core = unsafe { ptr::read(&raw const this.core) };
        QueuePair {
            raw: this.raw,
            core,
            door,
            free,
            creator: this.creator,
            controller,
            shape: PhantomData,
        }
    }

    /// Ends the pair as its drop does, and answers the final [`Ledger`]: the free runs, every
    /// command still out is ended by the driver as "aborted, queue deleted", no handler runs,
    /// and each lent value is dropped, counted `abandoned`. In a forked child no call is made.
    pub fn finish(self) -> Ledger {
        let this = ManuallyDrop::new(self);
        let (raw, ours) = (this.raw.as_ptr(), this.is_ours());
        // SAFETY: `this` is never used or dropped again, so the field is moved out once.
        let free = unsafe { ptr::read(&raw const this.free) };
        // SAFETY: as above; the count is given back after the free, below.
        let controller = unsafe { ptr::read(&raw const this.controller) };
        // The owner's rule: inside a handler of another pair of the controller the free is
        // refused, and the pair kept for good.
        let kept = ours && this.core.refused_here();
        if kept {
            this.door.keep();
        }
        this.door.end(
            || {
                if ours && !kept {
                    quiesced(&controller, &this.core, || {
                        // SAFETY: the pair is live and is not used again: its drop does not
                        // run. No handler is set, so the callbacks the free runs only mark
                        // their leases ended. It answers 0.
                        let _ = unsafe { free.always().spdk_nvme_ctrlr_free_io_qpair(raw) };
                    });
                }
            },
            drain::kept,
        );
        let ledger = this.door.ledger();
        // SAFETY: as above: the door, with the custody table it owns, is dropped once, and
        // then the core its trampolines reached (unless the pair is kept).
        drop(unsafe { ptr::read(&raw const this.door) });
        if !kept {
            // SAFETY: as above.
            drop(ManuallyDrop::into_inner(unsafe {
                ptr::read(&raw const this.core)
            }));
            drop(ManuallyDrop::into_inner(controller));
        }
        ledger
    }

    /// How many software aborts the pair holds back: commands SPDK ended in software that no
    /// controller word covers yet. Their parts are still the device's.
    #[must_use]
    pub fn held(&self) -> usize {
        self.core.held()
    }

    /// Whether this process made the pair: a forked child frees nothing of its parent's.
    fn is_ours(&self) -> bool {
        self.creator.is_current(self.free.world())
    }
}

impl<W: World, T, H, const N: usize> QueuePair<W, T, Inline<H>, N>
where
    H: FnMut(T, Completion, &mut Within<'_, W, T, N>),
{
    /// The adapter, asked for by name: the same pair, its completions kept for the program
    /// to take with [`next`](QueuePair::next). It needs no storage of its own: the queue is
    /// threaded through the lease slots. A slot stays taken until its completion is taken.
    ///
    /// It is sound with commands out: the driver still calls the function their submits gave
    /// it, which finds no handler set and queues. There is no conversion back. The function a
    /// submit hands the driver is compiled for one handler type, so a pair that came back
    /// with another type would run the first type's code on the second's value:
    ///
    /// ```compile_fail,E0599
    /// use devlib::lease::Inline;
    /// use devlib_spdk::{Completion, Dma, QueuePair, Within};
    /// fn swapped<W, H>(pair: QueuePair<W, Dma<W>, Inline<H>, 8>)
    /// where
    ///     W: worldports::World,
    ///     H: FnMut(Dma<W>, Completion, &mut Within<'_, W, Dma<W>, 8>),
    /// {
    ///     let _ = pair.into_polled().into_inline(); // refused: no such conversion
    /// }
    /// ```
    #[must_use]
    pub fn into_polled(self) -> QueuePair<W, T, Polled, N> {
        self.reshaped()
    }
}

impl<W: World, T, const N: usize> QueuePair<W, T, Polled, N> {
    /// Makes the pair `spec` declares as a queue of completions: what
    /// `QueuePair::new(..).into_polled()` makes, for a program that has no handler to name.
    ///
    /// # Errors
    ///
    /// As [`new`](QueuePair::new)'s.
    ///
    /// # Safety
    ///
    /// As [`new`](QueuePair::new)'s.
    #[track_caller]
    pub unsafe fn polled<'c, 'a, L>(
        lib: &Bound<W, L>,
        spec: QueuePairSpec<'c, 'a, W>,
        store: Leases<T, N, Completion>,
    ) -> Result<Self, CreateError<QueuePairSpec<'c, 'a, W>>>
    where
        L: Binds<spdk_nvme_ctrlr_alloc_io_qpair> + Binds<spdk_nvme_ctrlr_free_io_qpair>,
    {
        // SAFETY: by this function's contract.
        unsafe { Self::alloc(lib, spec, store) }
    }
}

/// Runs `free` (`spdk_nvme_ctrlr_free_io_qpair`) under the pair's hold and then the
/// controller's admin queue: on the PCI bus the free sends Delete SQ and Delete CQ and polls
/// the admin queue, and no reset of the controller runs meanwhile.
fn quiesced<W: World>(controller: &Controller<W>, core: &Core, free: impl FnOnce()) {
    let held = core.hold().ok();
    let queue = controller.admin();
    free();
    drop(queue);
    drop(held);
}

impl<W: World, T, D: Delivery, const N: usize> Drop for QueuePair<W, T, D, N> {
    fn drop(&mut self) {
        let (raw, free, ours) = (self.raw.as_ptr(), &self.free, self.is_ours());
        let (controller, core) = (&*self.controller, &**self.core);
        // The owner's rule: inside a handler of another pair of the controller the free is
        // refused, and the pair kept for good (its slots, its core and its count).
        let kept = ours && core.refused_here();
        if kept {
            self.door.keep();
        }
        // Inside one of the pair's own dispatch points the door refuses, and counts it: safe
        // code cannot get here, a raw copy can, and a free there is the fault above.
        self.door.end(
            || {
                if ours && !kept {
                    quiesced(controller, core, || {
                        // SAFETY: the pair is live and this value owns it. No handler is set,
                        // so the callbacks the free runs only mark their leases ended. It
                        // answers 0.
                        let _ = unsafe { free.always().spdk_nvme_ctrlr_free_io_qpair(raw) };
                    });
                }
            },
            drain::kept,
        );
        if !kept {
            // SAFETY: dropped once, here; the field is never used again.
            unsafe { ManuallyDrop::drop(&mut self.core) };
            // SAFETY: as above.
            unsafe { ManuallyDrop::drop(&mut self.controller) };
        }
    }
}

impl<W: World, T, D: Delivery, const N: usize> fmt::Debug for QueuePair<W, T, D, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QueuePair")
            .field("raw", &self.raw)
            .field("outstanding", &self.door.outstanding())
            .finish_non_exhaustive()
    }
}

impl<W: World, T, D: Delivery, const N: usize> Completes for QueuePair<W, T, D, N> {
    type Lent = T;
    type Status = Completion;
    type Delivery = D;
    fn outstanding(&self) -> u32 {
        QueuePair::outstanding(self)
    }
}

impl<W: World, T, D: Delivery, const N: usize> QueuePair<W, T, D, N> {
    /// Gives the pair up without freeing it, for a program that frees it itself, where no
    /// lease is out, before the controller's last count is dropped (the detach frees every
    /// pair of the controller). With one out the pair comes back: the device still holds what
    /// was lent.
    ///
    /// # Errors
    ///
    /// The pair itself, where a lease is out.
    pub fn into_raw(self) -> Result<*mut abi::spdk_nvme_qpair, Self> {
        if self.door.outstanding() != 0 {
            return Err(self);
        }
        let this = ManuallyDrop::new(self);
        let raw = this.raw.as_ptr();
        // The table is given back with nothing out and no call made.
        this.door.end(|| (), |lent, _| drop(lent));
        // SAFETY: `this` is never used or dropped again, so the door, with the custody table
        // it owns, is moved out and dropped once.
        drop(unsafe { ptr::read(&raw const this.door) });
        // SAFETY: as above, the core.
        drop(ManuallyDrop::into_inner(unsafe {
            ptr::read(&raw const this.core)
        }));
        // SAFETY: as above, the count.
        drop(ManuallyDrop::into_inner(unsafe {
            ptr::read(&raw const this.controller)
        }));
        spent(this, |this| &this.free);
        Ok(raw)
    }
}
