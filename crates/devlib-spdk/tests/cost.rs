//! What the lease and its delivery cost on the real library: reads of one block from a bdev
//! of memory, 1 and 32 at a time, three ways. *Bare* is the rows with the test's own
//! `extern "C"` callback and a counter, which is what a program writes by hand. *Inline* is
//! [`BlockQueue`] in the library's own shape, a handler called inside the poll. *Polled* is
//! its adapter: completions taken with `next()` after the poll.
//!
//! A debug build runs each briefly, to hold the three to one another; the figures that mean
//! something are a release build's (`cargo test --release -p devlib-spdk --test cost --
//! --nocapture`), printed in one line starting `cost:`.
//!
//! No drive, no card, no huge pages and no privilege: a default test. The env layer starts
//! once per process, so this file is one test. Where SPDK is absent, the test says so and
//! passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::cell::Cell;
use core::ffi::c_void;
use core::ptr::NonNull;
use std::time::Instant;

use common::stage::{self, no_event};
use common::{Bound, spdk, start_env};
use devlib::lease::{Inline, Leases, Polled};
use devlib_spdk::{
    BdevDesc, BdevDescSpec, BlockQueue, Dma, DmaSpec, IoChannel, IoChannelSpec, Span, WithinThread,
    abi,
};
use worldports_host::Host;

const RUNTIME: &str = r#"{ "subsystems": [ { "subsystem": "bdev", "config": [
  { "method": "bdev_malloc_create", "params": { "name": "Malloc0", "num_blocks": 32768, "block_size": 512 } } ] } ] }"#;

/// Room for 32 requests at once: the tests' own pool is 16.
const POOL: &str = r#", { "method": "bdev_set_options", "params": { "bdev_io_pool_size": 256, "bdev_io_cache_size": 64 } }"#;

/// The most requests out at once.
const SLOTS: usize = 32;
/// Reads per measurement, and how many times each is measured (the least is reported).
const READS: u32 = if cfg!(debug_assertions) {
    3_200
} else {
    640_000
};
const TAKES: usize = if cfg!(debug_assertions) { 1 } else { 7 };

type Queue<D> = BlockQueue<Host, Dma<Host>, D, SLOTS>;
type Within<'a> = WithinThread<'a, Host, Dma<Host>, SLOTS>;

/// What the bare callback is handed: the table, to free the request, and a count.
struct Bare<'a> {
    s: &'a Bound<Host>,
    done: Cell<u32>,
}

/// The bare callback: frees the request and counts it.
unsafe extern "C" fn bare(request: *mut abi::spdk_bdev_io, ok: bool, arg: *mut c_void) {
    // SAFETY: `arg` is the `Bare` the request was submitted with, which outlives it.
    let state = unsafe { &*arg.cast::<Bare<'_>>() };
    // SAFETY: the request has finished and is freed once, on its thread.
    unsafe { state.s.spdk_bdev_free_io(request) };
    state.done.set(state.done.get() + u32::from(ok));
}

// One submit of each kind, kept out of line so that its instructions can be read.

#[inline(never)]
fn submit_bare(s: &Bound<Host>, ch: &IoChannel<Host>, buf: &mut Dma<Host>, state: &Bare<'_>) {
    let arg = core::ptr::from_ref(state).cast_mut().cast();
    let (d, c) = (ch.desc().as_ptr(), ch.as_ptr());
    // SAFETY: the channel is the thread's; the buffer is a block and is left alone until the
    // callback has run; `state` outlives the request.
    let rc = unsafe { s.spdk_bdev_read_blocks(d, c, buf.as_mut_ptr(), 0, 1, bare, arg) };
    assert_eq!(rc, 0);
}

#[inline(never)]
fn submit_inline<H>(
    queue: &mut Queue<Inline<H>>,
    s: &Bound<Host>,
    ch: &IoChannel<Host>,
    buf: Dma<Host>,
    handler: &mut H,
) where
    H: FnMut(Dma<Host>, bool, &mut Within<'_>),
{
    let at = Span {
        offset: 0,
        count: 1,
    };
    // SAFETY: the channel is the thread's, and the buffer is a block.
    let taken = unsafe { queue.read(s, ch, at, buf, handler) };
    assert!(taken.is_ok());
}

#[inline(never)]
fn submit_polled(queue: &mut Queue<Polled>, s: &Bound<Host>, ch: &IoChannel<Host>, buf: Dma<Host>) {
    let at = Span {
        offset: 0,
        count: 1,
    };
    // SAFETY: the channel is the thread's, and the buffer is a block.
    let taken = unsafe { queue.read(s, ch, at, buf) };
    assert!(taken.is_ok());
}

#[inline(never)]
fn take_polled(queue: &mut Queue<Polled>, pool: &mut Vec<Dma<Host>>) -> u32 {
    let mut taken = 0;
    while let Some((buf, ok)) = queue.next() {
        pool.push(buf);
        taken += u32::from(ok);
    }
    taken
}

/// Gives a closure the handler's signature for a channel that lives for `'ch`.
fn handler<F: FnMut(Dma<Host>, bool, &mut Within<'_>)>(f: F) -> F {
    f
}

/// The least of the takes, in nanoseconds a read.
fn least(mut once: impl FnMut() -> f64) -> f64 {
    (0..TAKES).map(|_| once()).fold(f64::INFINITY, f64::min)
}

fn per_read(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1e9 / f64::from(READS)
}

#[expect(
    clippy::too_many_lines,
    reason = "three loops of one shape, kept side by side"
)]
#[test]
fn a_read_costs_this_much_bare_inline_and_polled() {
    let Some(s) = spdk(&Host) else { return };
    let _env = start_env(&s, c"devlib-cost");
    let thread = stage::up_with(&s, POOL);
    // SAFETY: no configuration is being loaded.
    unsafe { s.spdk_rpc_set_state(abi::SPDK_RPC_RUNTIME) };
    assert_eq!(stage::load(&s, thread, RUNTIME), 0, "the bdev is made");
    let block = DmaSpec {
        len: 512,
        align: 4096,
        node: None,
    };
    let mut pool: Vec<Dma<Host>> = (0..SLOTS)
        // SAFETY: the env layer is started.
        .map(|_| unsafe { Dma::new(&s, block) }.expect("memory"))
        .collect();
    let spec = BdevDescSpec {
        name: c"Malloc0",
        write: false,
        event: no_event,
        ctx: core::ptr::null_mut(),
    };
    // SAFETY: the subsystems are started, the thread stays current, no event is expected.
    let desc = unsafe { BdevDesc::new(&s, spec) }.expect("the malloc bdev");
    // SAFETY: the thread that opened is current and stays so.
    let ch = unsafe { IoChannel::new(&s, IoChannelSpec { desc: &desc }) }.expect("a channel");
    let thread_at = NonNull::new(thread).expect("a thread");
    let mut figures = Vec::new();

    for depth in [1_u32, 32] {
        let rounds = READS / depth;

        // Bare: the rows, a callback and a counter.
        let state = Bare {
            s: &s,
            done: Cell::new(0),
        };
        let bare_ns = least(|| {
            state.done.set(0);
            let started = Instant::now();
            for round in 1..=rounds {
                for buf in pool.iter_mut().take(depth as usize) {
                    submit_bare(&s, &ch, buf, &state);
                }
                while state.done.get() < round * depth {
                    // SAFETY: the thread is current.
                    unsafe { s.spdk_thread_poll(thread, 0, 0) };
                }
            }
            per_read(started)
        });

        // Inline: the handler is called inside the poll, and puts the buffer back.
        let leases = Leases::<Dma<Host>, SLOTS, bool>::new();
        let done = Cell::new(0_u32);
        let free = core::cell::RefCell::new(core::mem::take(&mut pool));
        let mut on_done = handler(|buf, ok, _| {
            free.borrow_mut().push(buf);
            done.set(done.get() + u32::from(ok));
        });
        // SAFETY: the thread is live and current, and polled through the queue alone.
        let mut queue = unsafe { BlockQueue::new(&s, thread_at, leases) };
        let inline_ns = least(|| {
            done.set(0);
            let started = Instant::now();
            for round in 1..=rounds {
                for _ in 0..depth {
                    let buf = free.borrow_mut().pop().expect("a free buffer");
                    submit_inline(&mut queue, &s, &ch, buf, &mut on_done);
                }
                while done.get() < round * depth {
                    // SAFETY: the thread is current.
                    unsafe { queue.poll(&s, 0, &mut on_done) };
                }
            }
            per_read(started)
        });
        let ledger = queue.close(&mut on_done);
        assert_eq!((ledger.out, ledger.undeclared, ledger.stray), (0, 0, 0));
        pool = free.into_inner();
        assert_eq!(pool.len(), SLOTS);

        // Polled: completions wait in the table and are taken after the poll.
        let leases = Leases::<Dma<Host>, SLOTS, bool>::new();
        // SAFETY: as the inline queue's.
        let mut queue: Queue<Polled> = unsafe { BlockQueue::polled(&s, thread_at, leases) };
        let polled_ns = least(|| {
            let started = Instant::now();
            for _ in 0..rounds {
                for _ in 0..depth {
                    let buf = pool.pop().expect("a free buffer");
                    submit_polled(&mut queue, &s, &ch, buf);
                }
                let mut taken = 0;
                while taken < depth {
                    // SAFETY: the thread is current.
                    unsafe { queue.poll(&s, 0) };
                    taken += take_polled(&mut queue, &mut pool);
                }
            }
            per_read(started)
        });
        assert_eq!((queue.outstanding(), pool.len()), (0, SLOTS));
        drop(queue);
        figures.push((depth, bare_ns, inline_ns, polled_ns));
    }

    drop(ch);
    drop(desc);
    stage::down(&s, thread);
    pool.clear();
    let line: Vec<String> = figures
        .iter()
        .map(|(depth, bare, inline, polled)| {
            format!(
                "{depth} at a time: bare {bare:.1} ns a read, inline {inline:.1} ({:+.1}), \
                 polled {polled:.1} ({:+.1})",
                inline - bare,
                polled - bare
            )
        })
        .collect();
    eprintln!(
        "cost: {READS} one-block reads of a bdev of memory, least of {TAKES}, {} build; {}",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        line.join("; ")
    );
}
