//! A pair's completions inside a submit: after a controller reset the driver ends the
//! commands that were out where it next looks at the pair, and a submit made before the
//! pair's poll is that place. A submit is a dispatch point of the owner (it borrows the pair
//! mutably and takes the handler), so a handler that tries to take the pair out of the holder
//! it shares with the program is refused, and the pair outlives the submit. The ledger says
//! that no completion arrived outside a dispatch point.
//!
//! SPDK's own NVMe-over-TCP target runs as a helper process on 127.0.0.1 and serves memory.
//! The env layer starts once per process, so this file is one test. Where SPDK or its
//! `nvmf_tgt` is absent, the test says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::cell::{Cell, RefCell};
use std::ffi::CString;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use common::target::{self, Target};
use common::{spdk, start_env};
use devlib::lease::{Inline, Leases, Ledger, SubmitError};
use devlib::test_util::absent;
use devlib_spdk::abi::{self, spdk_nvme_generic_command_status_code as sc};
use devlib_spdk::{
    Blocks, Completion, Controller, ControllerSpec, Dma, DmaSpec, QueuePair, QueuePairSpec, Within,
};
use worldports_host::Host;

/// No wait here is longer.
const LIMIT: Duration = Duration::from_secs(10);

/// The handler, as a program that keeps its pair where the handler can reach it would write
/// it: a boxed closure, so that the holder's type can be named.
type Handler<'x> = Box<dyn FnMut(Dma<Host>, Completion, &mut Within<'_, Host, Dma<Host>, 8>) + 'x>;

/// The pair where a handler can reach it.
type Holder<'x> = RefCell<Option<QueuePair<Host, Dma<Host>, Inline<Handler<'x>>, 8>>>;

/// What the handler saw.
#[derive(Default)]
struct Case {
    ran: Cell<u32>,
    aborted: Cell<u32>,
    /// How often the handler asked the holder for the pair, to drop it, and was refused.
    refused: Cell<u32>,
    /// How often it got the pair, and dropped it.
    dropped: Cell<u32>,
}

#[test]
fn a_submit_after_a_reset_runs_the_callbacks_and_none_can_drop_the_pair() {
    let Some(s) = spdk(&Host) else { return };
    let Some(program) = target::program() else {
        return absent("SPDK is installed without its nvmf_tgt program");
    };
    let tgt = Target::start(&program, Path::new(env!("CARGO_TARGET_TMPDIR")), LIMIT);
    let env = start_env(&s, c"devlib-reset");
    let words = CString::new(format!(
        "trtype:TCP adrfam:IPv4 traddr:127.0.0.1 trsvcid:{} subnqn:{}",
        tgt.port,
        target::NQN
    ))
    .expect("no NUL");
    let mut here = abi::spdk_nvme_transport_id::default();
    // SAFETY: `here` is valid for the write and the words are a C string.
    let parsed = unsafe { s.spdk_nvme_transport_id_parse(&raw mut here, words.as_ptr()) };
    assert_eq!(parsed, 0);
    let page = DmaSpec {
        len: 4096,
        align: 4096,
        node: None,
    };
    let case = Case::default();
    let pool = RefCell::new(
        (0..4)
            // SAFETY: the env layer is started.
            .map(|_| unsafe { Dma::new(&s, page) }.expect("memory"))
            .collect::<Vec<_>>(),
    );
    let take = || pool.borrow_mut().pop().expect("a free buffer");
    let leases = Leases::<Dma<Host>, 8, Completion>::new();
    let spec = ControllerSpec {
        trid: &here,
        opts: None,
    };
    // SAFETY: the env layer is started in this process and world.
    let ctrlr = unsafe { Controller::new(&s, &env, spec) }.expect("the target answers");
    let c = ctrlr.as_ptr();
    // SAFETY: the controller is attached.
    let ns = unsafe { s.spdk_nvme_ctrlr_get_ns(c, 1) };
    let at = Blocks {
        ns,
        lba: 0,
        count: 8,
        flags: 0,
    };
    let (answer, ledger) = {
        let holder: Rc<Holder<'_>> = Rc::new(RefCell::new(None));
        let reach = Rc::downgrade(&holder);
        // Counts, and then tries what safe code can: take the pair out of the holder and
        // drop it.
        let (case, pool) = (&case, &pool);
        let mut handler: Handler<'_> = Box::new(move |buf, cpl, _| {
            case.ran.set(case.ran.get() + 1);
            if u32::from(cpl.status().sc()) == sc::ABORTED_SQ_DELETION.0 {
                case.aborted.set(case.aborted.get() + 1);
            }
            pool.borrow_mut().push(buf);
            let holder = reach.upgrade().expect("the holder outlives its pair");
            match holder.try_borrow_mut() {
                Ok(mut held) => {
                    drop(held.take());
                    case.dropped.set(case.dropped.get() + 1);
                }
                Err(_) => case.refused.set(case.refused.get() + 1),
            }
        });
        let pair_of = QueuePairSpec {
            controller: &ctrlr,
            opts: None,
        };
        // SAFETY: this thread alone uses the pair, and only through this value.
        *holder.borrow_mut() =
            Some(unsafe { QueuePair::new(&s, pair_of, leases) }.expect("a pair"));
        let read = |handler: &mut _| {
            let mut held = holder.borrow_mut();
            let pair = held.as_mut().expect("the pair is in its holder");
            // SAFETY: the namespace is the attached controller's and the buffer is 8 of its
            // blocks.
            unsafe { pair.read(&s, at, take(), handler) }
        };
        // First a poll through the holder: it borrows the pair as the submit will, so the
        // handler it runs is refused the same way.
        read(&mut handler).expect("queued");
        let until = Instant::now() + LIMIT;
        while case.ran.get() == 0 {
            let mut held = holder.borrow_mut();
            let pair = held.as_mut().expect("the pair is in its holder");
            // SAFETY: the pair is this thread's.
            let got = unsafe { pair.poll(&s, 0, &mut handler) };
            assert!(got >= 0, "{got}");
            assert!(Instant::now() < until, "no completion within {LIMIT:?}");
        }
        assert_eq!(
            (case.ran.get(), case.refused.get(), case.dropped.get()),
            (1, 1, 0),
            "inside the owner's poll the handler is refused the pair"
        );
        case.ran.set(0);
        case.refused.set(0);
        for _ in 0..3 {
            read(&mut handler).expect("queued");
        }
        assert_eq!(case.ran.get(), 0, "three reads out, none polled");

        // The reset is made on the controller, outside the pair: over TCP it ends none of the
        // pair's commands itself, which the ledger's `undeclared` confirms at the end.
        // SAFETY: no other thread uses the controller or its pair.
        assert_eq!(unsafe { s.spdk_nvme_ctrlr_reset(c) }, 0, "the reset");
        assert_eq!(case.ran.get(), 0, "the reset ran no handler of the pair");

        // No poll since the reset: the submit is where the driver next looks at the pair.
        let answer = match read(&mut handler) {
            Err(SubmitError::Refused { code, lent }) => {
                pool.borrow_mut().push(lent);
                code
            }
            other => panic!("the pair is disconnected: {other:?}"),
        };
        assert_eq!(answer, -6, "the pair is disconnected: ENXIO");
        assert_eq!(
            (case.ran.get(), case.aborted.get()),
            (3, 3),
            "the three commands that were out ended inside the submit, as aborted"
        );
        assert_eq!(
            (case.refused.get(), case.dropped.get()),
            (3, 0),
            "each handler asked the holder for the pair and was refused: the submit borrows it"
        );
        let pair = holder
            .borrow_mut()
            .take()
            .expect("the pair outlived the submit");
        // Outside every handler the close is the free, and it returns.
        let ledger = pair.close(&mut handler);
        (answer, ledger)
    };
    assert_eq!(
        (
            ledger.out,
            ledger.undeclared,
            ledger.abandoned,
            ledger.stray,
            ledger.refused_drops
        ),
        (0, 0, 0, 0, 0),
        "every completion arrived inside a dispatch point of the pair: {ledger:?}"
    );
    if Ledger::COUNTED {
        assert_eq!(
            (ledger.lent, ledger.returned, ledger.refused_back),
            (5, 4, 1)
        );
    }
    ctrlr.detach().expect("the controller is detached");
    pool.borrow_mut().clear();
    eprintln!(
        "reset: 3 reads out, a reset, and the next submit answered {answer} and ran 3 of 3 \
         handlers inside itself; 3 of 3 tries to drop the pair there were refused, and 1 of 1 \
         inside the owner's poll; 0 completions outside a dispatch point"
    );
}
