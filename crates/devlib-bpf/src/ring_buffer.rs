//! A reader of a ring-buffer map, owned: [`RingBuffer`], declared by a [`RingBufferSpec`].
//!
//! A BPF program writes records to the map; the reader hands each to a handler, inside the
//! call that polls. libbpf calls a C function for each record; the function here finds the
//! handler of the poll now running and calls it, and keeps a panic until the poll returns.

use core::any::Any;
use core::cell::Cell;
use core::ffi::{c_int, c_void};
use core::fmt;
use core::marker::PhantomData;
use core::ops::ControlFlow;
use core::ptr::{NonNull, null, null_mut};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use devlib::lease::{Completes, Delivery, Dispatches, Inline};
use devlib::{Binds, One};
use worldports::{Call, Os, Pid, World};

use crate::abi;
use crate::catalogue::{
    Bound, bpf_map__fd, ring_buffer__consume, ring_buffer__free, ring_buffer__new,
    ring_buffer__poll,
};
use crate::error::{CallError, CreateError};
use crate::map::Map;

/// A reader, declared: the ring-buffer map it reads.
#[derive(Clone, Copy, Debug)]
pub struct RingBufferSpec<'o> {
    /// The map, of kind `RINGBUF`, which the reader borrows for as long as it lives.
    pub map: Map<'o>,
}

/// What the C callback answers to stop a round: a code no call of libbpf's answers on its
/// own account from a poll or a consume.
const STOP: c_int = -devlib::errno::ECANCELED.get();

/// What the C callback is given as its context: the state of the poll now running.
struct Gate {
    /// The handler of the poll now running; null outside one.
    handler: Cell<*mut c_void>,
    /// How many records the handler was given in this poll.
    given: Cell<u32>,
    /// Whether the handler asked to stop, or panicked.
    stopped: Cell<bool>,
    /// What the handler panicked with, kept until the poll returns.
    panic: Cell<Option<Box<dyn Any + Send>>>,
    /// Records libbpf offered with no poll running: none, by its one call site.
    stray: Cell<u32>,
}

/// The function libbpf calls for each record, for a reader whose handler is an `H`.
///
/// # Safety
///
/// `ctx` is the `Gate` of a live reader made for handlers of type `H`; `data` is valid for
/// reads of `size` bytes until this returns.
unsafe extern "C" fn sample<H>(ctx: *mut c_void, data: *mut c_void, size: usize) -> c_int
where
    H: FnMut(&[u8]) -> ControlFlow<()>,
{
    // SAFETY: the gate lives as long as its reader, and is only ever shared.
    let gate = unsafe { &*ctx.cast::<Gate>() };
    let handler = gate.handler.get().cast::<H>();
    if handler.is_null() {
        gate.stray.set(gate.stray.get().saturating_add(1));
        return STOP;
    }
    // SAFETY: the record is `size` bytes in the ring, which stays mapped for this call.
    let record = unsafe { core::slice::from_raw_parts(data.cast::<u8>().cast_const(), size) };
    gate.given.set(gate.given.get().saturating_add(1));
    // SAFETY: the poll that set the pointer holds the handler exclusively until it returns,
    // and is itself waiting in libbpf: this is the handler's only use.
    let told = catch_unwind(AssertUnwindSafe(|| unsafe { (*handler)(record) }));
    match told {
        Ok(ControlFlow::Continue(())) => 0,
        Ok(ControlFlow::Break(())) => {
            gate.stopped.set(true);
            STOP
        }
        Err(panic) => {
            // An unwind must not cross libbpf's frames: it is kept, and raised again once
            // the poll has returned.
            gate.panic.set(Some(panic));
            gate.stopped.set(true);
            STOP
        }
    }
}

/// A reader of a ring-buffer map, owned: each record a BPF program wrote is handed to a
/// handler inside [`poll`](Self::poll) or [`consume`](Self::consume), in the order written,
/// and the reader is freed when dropped.
///
/// `D` says how records reach the program, and there is one answer so far:
/// [`Inline<H>`], a handler `H` called inside the poll, on the polling thread. The type has
/// no default: a layer above names the shape it builds on.
///
/// A handler is given the record's bytes, borrowed from the ring for the call: it copies
/// what it keeps. It answers `ControlFlow::Continue(())` to be given the next record, or
/// `Break(())` to end the round; the record it was given is consumed either way. It cannot
/// reach the reader, which the poll holds exclusively, so it cannot poll or free it.
///
/// A handler that panics ends the round; the panic goes on from the poll once libbpf has
/// returned, and the reader is as good as before: the ring's position is libbpf's, and it
/// was moved past that record.
///
/// | At the drop | What happens |
/// |---|---|
/// | in the process that made it | `ring_buffer__free`; the call is told to the world and always made. No handler runs, and records not yet read stay in the map |
/// | in a forked child | nothing |
///
/// It borrows its map's [`Object`](crate::Object), so the object is closed after its
/// readers are freed:
///
/// ```compile_fail,E0505
/// use core::ops::ControlFlow;
/// use devlib::lease::Inline;
/// use devlib_bpf::{Object, RingBuffer};
/// fn wrong_order<W: worldports::World>(
///     object: Object<W>,
///     make: impl for<'o> Fn(&'o Object<W>) -> RingBuffer<'o, W, Inline<fn(&[u8]) -> ControlFlow<()>>>,
/// ) {
///     let events = make(&object);
///     drop(object); // refused: `events` still borrows it
///     drop(events);
/// }
/// ```
///
/// Neither `Send` nor `Sync`, as its object is not shared; neither `Copy` nor `Clone`.
pub struct RingBuffer<'o, W: World, D: Delivery> {
    raw: NonNull<abi::ring_buffer>,
    gate: NonNull<Gate>,
    free: Bound<W, One<ring_buffer__free>>,
    made_by: Pid,
    map: PhantomData<&'o abi::bpf_object>,
    delivery: PhantomData<D>,
}

impl<'o, W: World, H> RingBuffer<'o, W, Inline<H>>
where
    H: FnMut(&[u8]) -> ControlFlow<()>,
{
    /// Makes a reader of the map `spec` names, for handlers of type `H`: the ring is mapped
    /// into the process, and nothing is read yet.
    ///
    /// # Errors
    ///
    /// libbpf's code, and the spec comes back in the error: `EINVAL` for a map that is no
    /// ring buffer; `ENOMEM`, `EMFILE` and `ENFILE` where the mapping or the event
    /// descriptor could not be made.
    #[track_caller]
    pub fn new<T>(
        lib: &Bound<W, T>,
        spec: RingBufferSpec<'o>,
    ) -> Result<Self, CreateError<RingBufferSpec<'o>>>
    where
        T: Binds<bpf_map__fd> + Binds<ring_buffer__new> + Binds<ring_buffer__free>,
    {
        // SAFETY: the map is live, as its object is borrowed by the spec.
        let fd = unsafe { lib.bpf_map__fd(spec.map.as_ptr()) };
        if fd < 0 {
            // A bare -1 is a map that was never created, which no map of an `Object` is.
            let code = if fd == -1 {
                -devlib::errno::EBADF.get()
            } else {
                fd
            };
            let e = CallError::negated(bpf_map__fd::ENTRY, code);
            return Err(CreateError {
                entry: e.entry,
                spec,
                source: e.source,
            });
        }
        let gate = Box::into_raw(Box::new(Gate {
            handler: Cell::new(null_mut()),
            given: Cell::new(0),
            stopped: Cell::new(false),
            panic: Cell::new(None),
            stray: Cell::new(0),
        }));
        // SAFETY: the descriptor is the live map's, which the object keeps open while this
        // reader borrows it; the callback and its context are sound to call from a poll of
        // this reader until it is freed, since the gate is freed only after it.
        let raw = unsafe { lib.ring_buffer__new(fd, sample::<H>, gate.cast(), null()) };
        let Some(raw) = NonNull::new(raw) else {
            let source = std::io::Error::last_os_error();
            // SAFETY: the gate came from `Box::into_raw` above and was given to no reader.
            drop(unsafe { Box::from_raw(gate) });
            return Err(CreateError {
                entry: ring_buffer__new::ENTRY,
                spec,
                source,
            });
        };
        Ok(Self {
            raw,
            // SAFETY: `Box::into_raw` answers no null pointer.
            gate: unsafe { NonNull::new_unchecked(gate) },
            free: lib.only::<ring_buffer__free>(),
            made_by: lib.world().os().getpid(),
            map: PhantomData,
            delivery: PhantomData,
        })
    }

    /// Waits up to `timeout_ms` milliseconds for the ring to have records (0: not at all;
    /// -1: without limit), then gives `handler` each, and answers how many it was given.
    ///
    /// # Errors
    ///
    /// libbpf's code: `EINTR`, a signal ended the wait.
    ///
    /// # Panics
    ///
    /// With what `handler` panicked with, once libbpf has returned.
    #[track_caller]
    pub fn poll<T>(
        &mut self,
        lib: &Bound<W, T>,
        timeout_ms: i32,
        handler: &mut H,
    ) -> Result<u32, CallError>
    where
        T: Binds<ring_buffer__poll>,
    {
        let raw = self.raw.as_ptr();
        // SAFETY: the reader is live and exclusively borrowed, so this thread alone polls
        // it; the gate holds `handler` for exactly this call.
        let answer = self.run(handler, || unsafe {
            lib.ring_buffer__poll(raw, timeout_ms)
        });
        self.settle(ring_buffer__poll::ENTRY, answer)
    }

    /// Gives `handler` each record the ring holds, without waiting, and answers how many it
    /// was given: 0 for an empty ring.
    ///
    /// # Errors
    ///
    /// None of libbpf's own: the answer is an error only where the world refuses the call.
    ///
    /// # Panics
    ///
    /// With what `handler` panicked with, once libbpf has returned.
    #[track_caller]
    pub fn consume<T>(&mut self, lib: &Bound<W, T>, handler: &mut H) -> Result<u32, CallError>
    where
        T: Binds<ring_buffer__consume>,
    {
        let raw = self.raw.as_ptr();
        // SAFETY: as in `poll`.
        let answer = self.run(handler, || unsafe { lib.ring_buffer__consume(raw) });
        self.settle(ring_buffer__consume::ENTRY, answer)
    }

    /// Runs one call of libbpf's with `handler` in the gate, and takes it out again
    /// whatever the call does.
    fn run(&mut self, handler: &mut H, call: impl FnOnce() -> c_int) -> c_int {
        /// Empties the gate when the call is over, also where the world's observer panics.
        struct Closed<'g>(&'g Gate);
        impl Drop for Closed<'_> {
            fn drop(&mut self) {
                self.0.handler.set(null_mut());
            }
        }
        // SAFETY: the gate lives as long as the reader, and is only ever shared.
        let gate = unsafe { self.gate.as_ref() };
        gate.given.set(0);
        gate.stopped.set(false);
        gate.handler.set(core::ptr::from_mut(handler).cast());
        let closed = Closed(gate);
        let answer = call();
        drop(closed);
        answer
    }

    /// What a poll answers, from libbpf's answer and what the gate saw.
    fn settle(&mut self, entry: &'static str, answer: c_int) -> Result<u32, CallError> {
        // SAFETY: as in `run`.
        let gate = unsafe { self.gate.as_ref() };
        if let Some(panic) = gate.panic.take() {
            resume_unwind(panic);
        }
        debug_assert_eq!(gate.stray.get(), 0, "a record came with no poll running");
        if answer < 0 && !gate.stopped.get() {
            return Err(CallError::negated(entry, answer));
        }
        Ok(gate.given.get())
    }
}

impl<W: World, D: Delivery> RingBuffer<'_, W, D> {
    /// The raw reader, never null, for the calls not wrapped here. Never pass it to
    /// `ring_buffer__free`: drop the `RingBuffer` instead.
    #[must_use]
    pub const fn as_ptr(&self) -> *mut abi::ring_buffer {
        self.raw.as_ptr()
    }

    /// Whether this process is a forked child of the one that made the reader.
    fn forked(&self) -> bool {
        self.free.world().os().getpid() != self.made_by
    }
}

impl<W: World, D: Delivery> Drop for RingBuffer<'_, W, D> {
    fn drop(&mut self) {
        if !self.forked() {
            // SAFETY: the reader is live, this value owns it, and no poll of it is running:
            // a poll borrows it exclusively.
            unsafe { self.free.always().ring_buffer__free(self.raw.as_ptr()) };
        }
        // SAFETY: the gate came from `Box::into_raw`, and libbpf, the only other holder of
        // the pointer, calls with it only inside a poll of this reader.
        drop(unsafe { Box::from_raw(self.gate.as_ptr()) });
    }
}

impl<W: World, D: Delivery> fmt::Debug for RingBuffer<'_, W, D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RingBuffer")
            .field("raw", &self.raw)
            .finish_non_exhaustive()
    }
}

/// A reader lends nothing and so has nothing outstanding: a record is the kernel's, lent to
/// the handler for one call.
impl<W: World, D: Delivery> Completes for RingBuffer<'_, W, D> {
    type Lent = ();
    type Status = ();
    type Delivery = D;

    fn outstanding(&self) -> u32 {
        0
    }
}

impl<W: World, T, H> Dispatches<Bound<W, T>, H> for RingBuffer<'_, W, Inline<H>>
where
    T: Binds<ring_buffer__consume>,
    H: FnMut(&[u8]) -> ControlFlow<()>,
{
    /// [`consume`](RingBuffer::consume): how many records the handler was given, or a
    /// negated code.
    unsafe fn dispatch(&mut self, lib: &Bound<W, T>, handler: &mut H) -> i32 {
        match self.consume(lib, handler) {
            Ok(given) => i32::try_from(given).unwrap_or(i32::MAX),
            Err(e) => e
                .error()
                .raw_os_error()
                .map_or(-devlib::errno::EIO.get(), i32::saturating_neg),
        }
    }
}

#[cfg(test)]
mod tests {
    use core::cell::Cell;
    use core::ffi::{c_int, c_void};
    use core::ops::ControlFlow;
    use core::ptr::null_mut;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::{Gate, STOP, sample};
    use crate::abi;

    fn gate() -> Gate {
        Gate {
            handler: Cell::new(null_mut()),
            given: Cell::new(0),
            stopped: Cell::new(false),
            panic: Cell::new(None),
            stray: Cell::new(0),
        }
    }

    /// The C callback of a reader whose handlers are of `handler`'s type. Asked before the
    /// gate is given the handler, which nothing else may touch from then on.
    fn callback<H: FnMut(&[u8]) -> ControlFlow<()>>(_: &H) -> abi::ring_buffer_sample_fn {
        sample::<H>
    }

    /// Calls the C callback as libbpf does.
    fn offer(callback: abi::ring_buffer_sample_fn, gate: &Gate, record: &mut [u8]) -> c_int {
        let ctx = core::ptr::from_ref(gate).cast_mut().cast::<c_void>();
        // SAFETY: the gate is live and made for the callback's handler type; the record is
        // valid for its length.
        unsafe { callback(ctx, record.as_mut_ptr().cast(), record.len()) }
    }

    #[test]
    fn the_callback_gives_the_running_polls_handler_each_record_and_obeys_its_answer() {
        let gate = gate();
        let mut seen = Vec::new();
        let mut handler = |record: &[u8]| {
            seen.push(record.to_vec());
            if record.len() == 2 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let c = callback(&handler);
        gate.handler.set(core::ptr::from_mut(&mut handler).cast());
        assert_eq!(offer(c, &gate, &mut [1, 2, 3]), 0);
        assert!(!gate.stopped.get());
        assert_eq!(offer(c, &gate, &mut []), 0, "an empty record is a record");
        assert_eq!(offer(c, &gate, &mut [9, 9]), STOP);
        assert!(gate.stopped.get());
        assert_eq!(gate.given.get(), 3);
        gate.handler.set(null_mut());
        assert_eq!(seen, [vec![1, 2, 3], vec![], vec![9, 9]]);
        assert!(gate.panic.take().is_none());
    }

    #[test]
    fn a_record_with_no_poll_running_reaches_no_handler() {
        let gate = gate();
        let handler = |_: &[u8]| -> ControlFlow<()> { unreachable!("no poll is running") };
        assert_eq!(offer(callback(&handler), &gate, &mut [1]), STOP);
        assert_eq!((gate.stray.get(), gate.given.get()), (1, 0));
    }

    #[test]
    fn a_panic_in_the_handler_is_kept_and_stops_the_round() {
        let gate = gate();
        let mut handler = |record: &[u8]| -> ControlFlow<()> { panic!("handler {}", record[0]) };
        let c = callback(&handler);
        gate.handler.set(core::ptr::from_mut(&mut handler).cast());
        let answer = catch_unwind(AssertUnwindSafe(|| offer(c, &gate, &mut [7])));
        assert_eq!(
            answer.ok(),
            Some(STOP),
            "nothing unwinds out of the callback"
        );
        gate.handler.set(null_mut());
        assert!(gate.stopped.get());
        let kept = gate.panic.take().expect("the panic is kept");
        assert_eq!(
            kept.downcast_ref::<String>().map(String::as_str),
            Some("handler 7")
        );
    }
}
