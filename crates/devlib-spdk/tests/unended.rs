//! A queue pair that does not end the ordinary way, over the loopback target: converted with
//! a command out, its dispatch point unwound by the caller's own panic, and forgotten with
//! commands out while its storage and its controller are dropped. One `#[test]`: the env
//! layer starts once per process.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::cell::Cell;
use std::ffi::CString;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use common::target::{self, Target};
use common::{spdk, start_env};
use devlib::lease::{Leases, Ledger};
use devlib_spdk::Tagged;
use devlib_spdk::abi;
use devlib_spdk::{
    Blocks, Completion, Controller, ControllerSpec, Dma, DmaSpec, QueuePair, QueuePairSpec, Within,
};
use worldports_host::Host;

const LIMIT: Duration = Duration::from_secs(10);

/// The program's word beside a buffer: it counts its drops.
struct Tag(Rc<Cell<u32>>);
impl Drop for Tag {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

#[test]
fn a_pair_that_does_not_end_the_ordinary_way() {
    let w = Host;
    let Some(s) = spdk(&w) else { return };
    let Some(program) = target::program() else {
        return;
    };
    let tgt = Target::start(&program, Path::new(env!("CARGO_TARGET_TMPDIR")), LIMIT);
    let env = start_env(&s, c"devlib-unended");
    let words = CString::new(format!(
        "trtype:TCP adrfam:IPv4 traddr:127.0.0.1 trsvcid:{} subnqn:{}",
        tgt.port,
        target::NQN
    ))
    .expect("no NUL");
    let mut here = abi::spdk_nvme_transport_id::default();
    // SAFETY: valid for the write; a C string.
    let parsed = unsafe { s.spdk_nvme_transport_id_parse(&raw mut here, words.as_ptr()) };
    assert_eq!(parsed, 0);
    let spec = ControllerSpec {
        trid: &here,
        opts: None,
    };
    let page = DmaSpec {
        len: 4096,
        align: 4096,
        node: None,
    };
    // SAFETY: the env layer is started.
    let take = || unsafe { Dma::new(&s, page) }.expect("memory");
    // SAFETY: the env layer is started in this process and world.
    let ctrlr = unsafe { Controller::new(&s, &env, spec) }.expect("the target answers");
    // SAFETY: the controller is attached.
    let ns = unsafe { s.spdk_nvme_ctrlr_get_ns(ctrlr.as_ptr(), 1) };
    let pair_of = QueuePairSpec {
        controller: &ctrlr,
        opts: None,
    };
    let at = Blocks {
        ns,
        lba: 0,
        count: 8,
        flags: 0,
    };

    // An inline pair is made polled with a command out. The driver still calls the function
    // the submit gave it; with no handler set it queues, and `next` hands the value back.
    {
        let ran = Cell::new(0_u32);
        let leases = Leases::<Dma<_>, 8, Completion>::new();
        let mut handler = |_: Dma<_>, _: Completion, _: &mut Within<'_, _, _, 8>| {
            ran.set(ran.get() + 1);
        };
        // SAFETY: this thread alone uses the pair, and only through this value.
        let mut pair = unsafe { QueuePair::new(&s, pair_of, leases) }.expect("a pair");
        // SAFETY: the namespace is the controller's and the buffer is 8 of its blocks.
        unsafe { pair.read(&s, at, take(), &mut handler) }.expect("queued");
        let mut pair = pair.into_polled();
        let until = Instant::now() + LIMIT;
        // SAFETY: the pair is this thread's.
        while unsafe { pair.poll(&s, 0) } == 0 {
            assert!(Instant::now() < until, "the read never completed");
        }
        assert!(pair.next().is_some(), "the completion waits in its slot");
        assert_eq!(ran.get(), 0, "no handler runs on a polled pair");
        assert_eq!(pair.finish().undeclared, 0);
    }

    // The caller's own panic inside `during` unwinds through the dispatch point. The pair's
    // drop is not refused afterwards: the driver's free ends the three commands.
    {
        let drops = Rc::new(Cell::new(0));
        let store = Leases::<Tagged<Dma<_>, Tag>, 8, Completion>::new();
        // SAFETY: this thread alone uses the pair, and only through this value.
        let mut pair = unsafe { QueuePair::polled(&s, pair_of, store) }.expect("a pair");
        for _ in 0..3 {
            // SAFETY: the namespace is the controller's and the buffer is 8 blocks.
            unsafe {
                pair.read(
                    &s,
                    at,
                    Tagged {
                        part: take(),
                        tag: Tag(drops.clone()),
                    },
                )
            }
            .expect("queued");
        }
        let caught = catch_unwind(AssertUnwindSafe(|| {
            pair.during(|| panic!("the caller's own panic, inside `during`"))
        }));
        assert!(caught.is_err());
        let ledger = pair.finish();
        assert_eq!((ledger.out, ledger.refused_drops), (0, 0));
        if Ledger::COUNTED {
            assert_eq!(ledger.abandoned, 3);
        }
        assert_eq!(
            drops.get(),
            3,
            "each lent value was dropped once, by the pair's end"
        );
    }

    // The pair is forgotten with three reads out, and its custody table with it; then the
    // controller is dropped: the detach frees the pair the driver still has and runs the
    // three callbacks. The slots they write are still there, and no buffer was freed under
    // the device: the table of an owner that never ended keeps both.
    let drops = Rc::new(Cell::new(0));
    {
        let store = Leases::<Tagged<Dma<_>, Tag>, 8, Completion>::new();
        // SAFETY: this thread alone uses the pair, and only through this value.
        let mut pair = unsafe { QueuePair::polled(&s, pair_of, store) }.expect("a pair");
        for _ in 0..3 {
            // SAFETY: the namespace is the controller's and the buffer is 8 blocks.
            unsafe {
                pair.read(
                    &s,
                    at,
                    Tagged {
                        part: take(),
                        tag: Tag(drops.clone()),
                    },
                )
            }
            .expect("queued");
        }
        assert_eq!(pair.ledger().out, 3);
        core::mem::forget(pair);
    }
    assert_eq!(
        drops.get(),
        0,
        "what the device may still write is not freed"
    );
    drop(ctrlr);
    assert_eq!(
        drops.get(),
        0,
        "the callbacks found their slots, and no handler"
    );
    println!(
        "unended: a conversion with a command out, a panic inside `during`, a forgotten pair: ok"
    );
    drop(tgt);
}
