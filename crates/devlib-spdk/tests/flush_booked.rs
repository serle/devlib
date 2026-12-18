//! A flush books what it is lent, as a read books its buffer: marked posted before the submit,
//! handed back still marked with the completion, and handed back unposted when the bdev
//! refuses. A part whose durability waits on the flush is the device's until then.
//!
//! On bdevs of memory (which flush) and of nothing (which refuse a flush, `ENOTSUP`): no drive,
//! no card, no huge pages and no privilege. The env layer starts once per process, so this file
//! is one test. Where SPDK is absent, the test says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::cell::Cell;
use core::ptr::NonNull;
use std::rc::Rc;
use std::time::Instant;

use common::stage::{self, LIMIT, no_event};
use common::{spdk, start_env};
use devlib::lease::{Leases, SubmitError};
use devlib_spdk::{BdevDesc, BdevDescSpec, BlockQueue, IoChannel, IoChannelSpec, Span, abi};
use worldports::Booked;
use worldports_host::Host;

const RUNTIME: &str = r#"{ "subsystems": [ { "subsystem": "bdev", "config": [
  { "method": "bdev_malloc_create", "params": { "name": "Malloc0", "num_blocks": 1024, "block_size": 512 } },
  { "method": "bdev_null_create", "params": { "name": "Null0", "num_blocks": 1024, "block_size": 512 } } ] } ] }"#;

/// What a flush is lent: a mark, and the count of marks and unposts the test reads.
struct Mark {
    posted: bool,
    seen: Rc<Cell<(u32, u32)>>,
}

// SAFETY: the mark books no memory: it records the poster's calls, which is what is tested.
unsafe impl Booked for Mark {
    fn mark_posted(&mut self) {
        self.posted = true;
        let (marked, unposted) = self.seen.get();
        self.seen.set((marked + 1, unposted));
    }
    fn unpost(&mut self) {
        self.posted = false;
        let (marked, unposted) = self.seen.get();
        self.seen.set((marked, unposted + 1));
    }
}

fn open(name: &core::ffi::CStr) -> BdevDescSpec<'_> {
    BdevDescSpec {
        name,
        write: true,
        event: no_event,
        ctx: core::ptr::null_mut(),
    }
}

#[test]
fn a_flush_books_what_it_is_lent_until_the_completion() {
    let Some(s) = spdk(&Host) else { return };
    let _env = start_env(&s, c"devlib-flush");
    let thread = stage::up(&s);
    // SAFETY: no configuration is being loaded.
    unsafe { s.spdk_rpc_set_state(abi::SPDK_RPC_RUNTIME) };
    assert_eq!(
        stage::load(&s, thread, RUNTIME),
        0,
        "the two bdevs are made"
    );
    // SAFETY: the subsystems are started, the thread stays current, no event is expected.
    let memory = unsafe { BdevDesc::new(&s, open(c"Malloc0")) }.expect("the malloc bdev");
    // SAFETY: as above.
    let nothing = unsafe { BdevDesc::new(&s, open(c"Null0")) }.expect("the null bdev");
    // SAFETY: the thread that opened is current and stays so.
    let ch = unsafe { IoChannel::new(&s, IoChannelSpec { desc: &memory }) }.expect("a channel");
    // SAFETY: as above.
    let null_ch =
        unsafe { IoChannel::new(&s, IoChannelSpec { desc: &nothing }) }.expect("a channel");

    let seen = Rc::new(Cell::new((0, 0)));
    let mark = || Mark {
        posted: false,
        seen: Rc::clone(&seen),
    };
    let thread_at = NonNull::new(thread).expect("a thread");
    // SAFETY: the thread is live and current until the queue is dropped, and is polled through
    // the queue alone while a request is out.
    let mut queue = unsafe { BlockQueue::polled(&s, thread_at, Leases::<Mark, 4, bool>::new()) };
    let all = Span {
        offset: 0,
        count: 1024,
    };

    // Taken: marked once, and handed back with the completion still marked.
    // SAFETY: the channel is the thread's.
    unsafe { queue.flush(&s, &ch, all, mark()) }.expect("queued");
    assert_eq!(seen.get(), (1, 0), "marked before the submit");
    let until = Instant::now() + LIMIT;
    let (back, ok) = loop {
        // SAFETY: the thread is current, and nothing else is due on it.
        assert!(unsafe { queue.poll(&s, 0) } >= 0);
        if let Some(done) = queue.next() {
            break done;
        }
        assert!(Instant::now() < until, "no completion within {LIMIT:?}");
    };
    assert!(
        ok && back.posted,
        "the completion hands it back still marked"
    );
    assert_eq!(seen.get(), (1, 0));

    // Refused by a bdev that has no flush: unposted, and handed back in the error.
    // SAFETY: as above.
    let refused = unsafe { queue.flush(&s, &null_ch, all, mark()) };
    let Err(SubmitError::Refused { code, lent }) = refused else {
        panic!("the null bdev refuses a flush");
    };
    assert_eq!(code, -95, "ENOTSUP");
    assert!(!lent.posted, "handed back unposted");
    assert_eq!(seen.get(), (2, 1), "marked, then unposted once");

    let ledger = queue.finish();
    assert_eq!((ledger.out, ledger.stray), (0, 0), "{ledger:?}");
    drop((ch, null_ch));
    drop((memory, nothing));
    stage::down(&s, thread);
    println!("flush: booked for the completion, and unposted when the null bdev refused");
}
