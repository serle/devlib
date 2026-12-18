//! The block-device layer through its owner, [`BlockQueue`], on a bdev of memory: a request
//! lends its buffer, the queue's poll gives it back to a handler, a handler submits again, a
//! refused request hands its buffer back, the polled adapter yields the same completions as
//! values, and a queue dropped with requests out waits for them.
//!
//! It also runs the one thing the library's source leaves open: whether a request that the
//! bdev layer splits into several has its callback called inside the submit. `Split0` is a
//! bdev of memory that splits every request at each 8 blocks.
//!
//! No drive, no card, no huge pages and no privilege: a default test. The env layer starts
//! once per process, so this file is one test. Where SPDK is absent, the test says so and
//! passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::cell::RefCell;
use core::ptr::NonNull;
use std::time::Instant;

use common::stage::{self, LIMIT, REQUESTS, no_event};
use common::{spdk, start_env};
use devlib::lease::{Leases, Ledger, SubmitError};
use devlib_spdk::Tagged;
use devlib_spdk::{
    BdevDesc, BdevDescSpec, BlockQueue, Dma, DmaSpec, IoChannel, IoChannelSpec, Span, WithinThread,
    abi,
};
use worldports_host::Host;

/// Two bdevs of memory; the second splits every request at each 8 blocks.
const RUNTIME: &str = r#"{ "subsystems": [ { "subsystem": "bdev", "config": [
  { "method": "bdev_malloc_create", "params": { "name": "Malloc0", "num_blocks": 32768, "block_size": 512 } },
  { "method": "bdev_malloc_create", "params": { "name": "Split0", "num_blocks": 1024, "block_size": 512, "optimal_io_boundary": 8 } } ] } ] }"#;

/// What a request lends: its buffer, and the test's own number for it.
type Lent = Tagged<Dma<Host>, u32>;

/// How many requests may be out: more than the bdev layer has, so that it runs out first.
const SLOTS: usize = 32;

fn open(name: &core::ffi::CStr) -> BdevDescSpec<'_> {
    BdevDescSpec {
        name,
        write: true,
        event: no_event,
        ctx: core::ptr::null_mut(),
    }
}

/// Gives a closure the handler's signature: a closure's own annotation cannot name the
/// `WithinThread`'s lifetime as higher-ranked.
fn handler<F>(f: F) -> F
where
    F: FnMut(Lent, bool, &mut WithinThread<'_, Host, Lent, SLOTS>),
{
    f
}

#[expect(
    clippy::too_many_lines,
    reason = "one walk, in the order a program makes it"
)]
#[test]
fn requests_lend_their_buffers_and_complete_through_the_queue() {
    let Some(s) = spdk(&Host) else { return };
    let _env = start_env(&s, c"devlib-queue");
    let thread = stage::up(&s);
    // SAFETY: no configuration is being loaded.
    unsafe { s.spdk_rpc_set_state(abi::SPDK_RPC_RUNTIME) };
    assert_eq!(
        stage::load(&s, thread, RUNTIME),
        0,
        "the two bdevs are made"
    );

    // 32 blocks each: the longest request here.
    let page = DmaSpec {
        len: 32 * 512,
        align: 4096,
        node: None,
    };
    let pool = RefCell::new(
        (0..24)
            // SAFETY: the env layer is started.
            .map(|_| unsafe { Dma::new(&s, page) }.expect("memory"))
            .collect::<Vec<_>>(),
    );
    let take = || pool.borrow_mut().pop().expect("a free buffer");
    let leases = Leases::<Lent, SLOTS, bool>::new();
    // SAFETY: the subsystems are started, the thread stays current, no event is expected.
    let desc = unsafe { BdevDesc::new(&s, open(c"Malloc0")) }.expect("the malloc bdev");
    // SAFETY: as above.
    let split = unsafe { BdevDesc::new(&s, open(c"Split0")) }.expect("the bdev that splits");
    // SAFETY: the thread that opened is current and stays so.
    let ch = unsafe { IoChannel::new(&s, IoChannelSpec { desc: &desc }) }.expect("a channel");
    // SAFETY: as above.
    let split_ch =
        unsafe { IoChannel::new(&s, IoChannelSpec { desc: &split }) }.expect("a channel");

    // How each request ended, by its number, and the first bytes a read brought back.
    let ends: RefCell<Vec<(u32, bool)>> = RefCell::new(Vec::new());
    let read_back: RefCell<Vec<(u32, Vec<u8>)>> = RefCell::new(Vec::new());
    let ended = |tag: u32| ends.borrow().iter().any(|(t, ok)| *t == tag && *ok);
    let bytes_of = |tag: u32| {
        let all = read_back.borrow();
        all.iter().find(|(t, _)| *t == tag).expect("read").1.clone()
    };
    let mut done = handler(|Tagged { part: buf, tag }, ok, within| {
        ends.borrow_mut().push((tag, ok));
        read_back.borrow_mut().push((tag, buf.as_slice().to_vec()));
        pool.borrow_mut().push(buf);
        if tag == 1 {
            // The write has ended: read it back, from inside the handler.
            // SAFETY: the channel is the thread's, and the buffer is longer than 8 blocks.
            unsafe {
                within.read(
                    &s,
                    &ch,
                    Span {
                        offset: 8,
                        count: 8,
                    },
                    Tagged {
                        part: take(),
                        tag: 2,
                    },
                )
            }
            .expect("a request freed by the queue is there for the handler");
        }
    });
    let thread_at = NonNull::new(thread).expect("a thread");
    // SAFETY: the thread is live and current until the queue is dropped, and is polled
    // through the queue alone while a request is out.
    let mut queue = unsafe { BlockQueue::new(&s, thread_at, leases) };
    // Polls the queue until request `$tag` has ended well: how many polls it took.
    macro_rules! finish {
        ($tag:expr) => {{
            let until = Instant::now() + LIMIT;
            let mut polls = 0_u32;
            while !ended($tag) {
                // SAFETY: the thread is current, and nothing else is due on it.
                let worked = unsafe { queue.poll(&s, 0, &mut done) };
                assert!(worked >= 0, "{worked}");
                polls += 1;
                assert!(Instant::now() < until, "no completion within {LIMIT:?}");
            }
            polls
        }};
    }

    // Write, and read back from inside the write's handler.
    let mut out = take();
    out.as_mut_slice()[..13].copy_from_slice(b"SPX 4500 call");
    // SAFETY: the channel is the thread's, and the buffer is longer than 8 blocks.
    unsafe {
        queue.write(
            &s,
            &ch,
            Span {
                offset: 8,
                count: 8,
            },
            Tagged { part: out, tag: 1 },
            &mut done,
        )
    }
    .expect("queued");
    assert_eq!(
        (
            ends.borrow().len(),
            queue.outstanding(),
            pool.borrow().len()
        ),
        (0, 1, 23),
        "queued: the handler waits for a poll, and the buffer is the device's"
    );
    finish!(2);
    assert_eq!(&bytes_of(2)[..13], b"SPX 4500 call");

    // A request the bdev layer splits: 32 blocks from block 4 cross four boundaries, so it
    // goes out as five. Does its handler run inside the submit?
    let mut wide = take();
    for (i, b) in wide.as_mut_slice().iter_mut().enumerate() {
        *b = u8::try_from(i % 251).expect("below 251");
    }
    let pattern = wide.as_slice().to_vec();
    let before = ends.borrow().len();
    // SAFETY: the channel is the thread's, and the buffer is 32 blocks.
    unsafe {
        queue.write(
            &s,
            &split_ch,
            Span {
                offset: 4,
                count: 32,
            },
            Tagged {
                part: wide,
                tag: 10,
            },
            &mut done,
        )
    }
    .expect("queued");
    let inside_split_write = ends.borrow().len() - before;
    let split_write_polls: u32 = finish!(10);
    let mut zeroed = take();
    zeroed.as_mut_slice().fill(0);
    let before = ends.borrow().len();
    // SAFETY: as the write.
    unsafe {
        queue.read(
            &s,
            &split_ch,
            Span {
                offset: 4,
                count: 32,
            },
            Tagged {
                part: zeroed,
                tag: 11,
            },
            &mut done,
        )
    }
    .expect("queued");
    let inside_split_read = ends.borrow().len() - before;
    let split_read_polls: u32 = finish!(11);
    assert_eq!(bytes_of(11), pattern, "the five parts came back as one");
    assert_eq!(
        (inside_split_write, inside_split_read),
        (0, 0),
        "a split request's handler ran in a later poll, not inside its submit"
    );

    // The bdev layer runs out of requests before the queue runs out of slots: the refused
    // one is handed its buffer back.
    let mut taken = 0_u32;
    let refused = loop {
        // SAFETY: as the first read.
        match unsafe {
            queue.read(
                &s,
                &ch,
                Span {
                    offset: 0,
                    count: 8,
                },
                Tagged {
                    part: take(),
                    tag: 100 + taken,
                },
                &mut done,
            )
        } {
            Ok(()) => taken += 1,
            Err(SubmitError::Refused { code, lent }) => {
                assert_eq!(lent.tag, 100 + taken);
                pool.borrow_mut().push(lent.part);
                break code;
            }
            Err(other) => panic!("{other:?}"),
        }
    };
    assert_eq!(
        (taken, refused),
        (REQUESTS, -12),
        "-ENOMEM with every request out"
    );
    assert_eq!(queue.outstanding(), REQUESTS);
    finish!(100 + taken - 1);
    assert!((100..100 + taken).all(ended));
    assert_eq!((queue.outstanding(), pool.borrow().len()), (0, 24));

    // That the bdev layer does split: each 32-block request on `Split0` takes a request for
    // itself and one for each part, so the pool of 16 runs out after a few of them, where
    // the same requests on `Malloc0` would all be taken. With no request free for a part,
    // the layer waits and goes on in a later poll: no handler runs inside a submit there
    // either.
    let before = ends.borrow().len();
    let mut wide_taken = 0_u32;
    let refused = loop {
        // SAFETY: as the split read.
        match unsafe {
            queue.read(
                &s,
                &split_ch,
                Span {
                    offset: 4,
                    count: 32,
                },
                Tagged {
                    part: take(),
                    tag: 400 + wide_taken,
                },
                &mut done,
            )
        } {
            Ok(()) => wide_taken += 1,
            Err(SubmitError::Refused { code, lent }) => {
                pool.borrow_mut().push(lent.part);
                break code;
            }
            Err(other) => panic!("{other:?}"),
        }
    };
    let inside_starved = ends.borrow().len() - before;
    assert_eq!(refused, -12);
    assert!(
        (1..REQUESTS / 2).contains(&wide_taken),
        "a split request takes several of the {REQUESTS} requests: {wide_taken} were taken"
    );
    assert_eq!(
        inside_starved, 0,
        "no handler inside a submit that ran out of requests"
    );
    finish!(400 + wide_taken - 1);
    assert!((400..400 + wide_taken).all(|tag| ended(tag) && bytes_of(tag) == pattern));
    assert_eq!((queue.outstanding(), pool.borrow().len()), (0, 24));

    // The same queue as a queue of completions: nothing of the test's runs inside the poll.
    let mut queue = queue.into_polled();
    // SAFETY: as the first read.
    unsafe {
        queue.read(
            &s,
            &ch,
            Span {
                offset: 8,
                count: 8,
            },
            Tagged {
                part: take(),
                tag: 200,
            },
        )
    }
    .expect("queued");
    let until = Instant::now() + LIMIT;
    let (Tagged { part: buf, tag }, ok) = loop {
        // SAFETY: the thread is current, and nothing else is due on it.
        let worked = unsafe { queue.poll(&s, 0) };
        assert!(worked >= 0, "{worked}");
        if let Some(ended) = queue.next() {
            break ended;
        }
        assert!(Instant::now() < until, "no completion within {LIMIT:?}");
    };
    assert_eq!(
        (tag, ok, &buf.as_slice()[..13]),
        (200, true, &b"SPX 4500 call"[..])
    );
    pool.borrow_mut().push(buf);

    // Dropped with two requests out: the drop polls the thread until both are back, and
    // their buffers are freed with it.
    for tag in [300, 301] {
        // SAFETY: as the first read.
        unsafe {
            queue.read(
                &s,
                &ch,
                Span {
                    offset: 0,
                    count: 8,
                },
                Tagged { part: take(), tag },
            )
        }
        .expect("queued");
    }
    // The queue holds one count of each channel it submitted on, however many requests went
    // out on it, and gives both back when it ends.
    assert_eq!((ch.counts(), split_ch.counts()), (2, 2));
    let ledger = queue.finish();
    assert_eq!((ch.counts(), split_ch.counts()), (1, 1));
    assert_eq!(
        (
            ledger.out,
            ledger.undeclared,
            ledger.stray,
            ledger.refused_drops
        ),
        (0, 0, 0, 0),
        "every completion arrived inside a dispatch point of the queue: {ledger:?}"
    );
    if Ledger::COUNTED {
        assert_eq!(
            (
                ledger.lent,
                ledger.returned,
                ledger.refused_back,
                ledger.abandoned
            ),
            (25 + u64::from(wide_taken), 21 + u64::from(wide_taken), 2, 2),
            "{ledger:?}"
        );
    }
    assert_eq!(
        pool.borrow().len(),
        22,
        "the two abandoned buffers were freed"
    );

    // The way down: channels, then descriptors, then the subsystems and the thread.
    drop((ch, split_ch));
    drop((desc, split));
    let exit_polls = stage::down(&s, thread);
    pool.borrow_mut().clear();
    eprintln!(
        "queue: a write, and its read-back submitted inside the handler; a request split in \
         five ran its handler {inside_split_write} times inside the write's submit and \
         {inside_split_read} inside the read's (done after {split_write_polls} and \
         {split_read_polls} polls); {wide_taken} such requests taken before -ENOMEM, where \
         {taken} unsplit ones are, and {inside_starved} handlers inside those submits; 1 taken from the \
         polled queue; a drop with 2 out waited for both; the thread exited after {exit_polls} \
         polls"
    );
}
