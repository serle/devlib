//! A mock library, standing for C: raw pointers, `extern "C"`, and callbacks that may call
//! back in.
//!
//! It models the three places SPDK's NVMe driver runs a command's callback: inside a poll,
//! inside a submit after a reset, and inside the free of a pair with commands out. It can
//! also lose a command (never call back), call one twice (a library fault) and complete one
//! inside its own submit. Its state is all `Cell`s, reached by shared reference only, since a
//! callback it runs may call it again.

use core::cell::Cell;
use core::ffi::{c_int, c_void};

/// A command's callback.
pub type CmdCb = unsafe extern "C" fn(arg: *mut c_void, status: c_int);

/// Success.
pub const OK: c_int = 0;
/// The status of a command ended by a reset or a free.
pub const ABORTED: c_int = -125;
/// A submit on a pair that was reset.
pub const ENXIO: c_int = -6;
/// A submit on a full pair.
pub const ENOMEM: c_int = -12;
const DEPTH: usize = 64;

#[derive(Clone, Copy)]
struct Cmd {
    cb: CmdCb,
    arg: *mut c_void,
}

/// The mock's queue pair.
pub struct MockPair {
    out: [Cell<Option<Cmd>>; DEPTH],
    head: Cell<usize>,
    len: Cell<usize>,
    depth: usize,
    reset_pending: Cell<bool>,
    lose_next: Cell<bool>,
    twice_next: Cell<bool>,
    inline_next: Cell<bool>,
    /// How many polls were made.
    pub polls: Cell<u64>,
}

impl MockPair {
    /// Pops the oldest command.
    fn pop(&self) -> Option<Cmd> {
        if self.len.get() == 0 {
            return None;
        }
        let at = self.head.get();
        self.head.set((at + 1) % DEPTH);
        self.len.set(self.len.get() - 1);
        self.out[at].take()
    }

    /// Ends every command out as aborted.
    ///
    /// # Safety
    ///
    /// Each command's callback is sound to call with its argument.
    unsafe fn abort_all(&self) {
        while let Some(cmd) = self.pop() {
            // SAFETY: by this function's contract.
            unsafe { (cmd.cb)(cmd.arg, ABORTED) };
        }
    }
}

/// Makes a pair that holds at most `depth` commands.
///
/// # Safety
///
/// None: `unsafe` as a C function is.
pub unsafe extern "C" fn mock_alloc(depth: u32) -> *mut MockPair {
    Box::into_raw(Box::new(MockPair {
        out: [const { Cell::new(None) }; DEPTH],
        head: Cell::new(0),
        len: Cell::new(0),
        depth: (depth as usize).min(DEPTH),
        reset_pending: Cell::new(false),
        lose_next: Cell::new(false),
        twice_next: Cell::new(false),
        inline_next: Cell::new(false),
        polls: Cell::new(0),
    }))
}

/// Queues a command. After a reset the next submit aborts every command that was out, running
/// each callback INSIDE this call, and answers `-ENXIO` without queueing the new one.
///
/// # Safety
///
/// `p` is a live pair, and `cb` is sound to call with `arg` until it has been.
#[inline(never)]
pub unsafe extern "C" fn mock_submit(p: *mut MockPair, cb: CmdCb, arg: *mut c_void) -> c_int {
    // SAFETY: a live pair by the contract, and shared references are all that ever reach it.
    let pair = unsafe { &*p };
    if pair.reset_pending.replace(false) {
        // SAFETY: each command's callback is sound by its own submit's contract.
        unsafe { pair.abort_all() };
        return ENXIO;
    }
    if pair.len.get() == pair.depth {
        return ENOMEM;
    }
    if pair.lose_next.replace(false) {
        return OK; // taken, and never called back: not even at the free
    }
    if pair.inline_next.replace(false) {
        // SAFETY: by this function's contract. It completes before the submit returns.
        unsafe { cb(arg, OK) };
        return OK;
    }
    let at = (pair.head.get() + pair.len.get()) % DEPTH;
    pair.out[at].set(Some(Cmd { cb, arg }));
    pair.len.set(pair.len.get() + 1);
    OK
}

/// Runs the callbacks of up to `most` commands (0: all), oldest first.
///
/// # Safety
///
/// `p` is a live pair.
#[inline(never)]
pub unsafe extern "C" fn mock_poll(p: *mut MockPair, most: u32) -> c_int {
    // SAFETY: as `mock_submit`'s.
    let pair = unsafe { &*p };
    pair.polls.set(pair.polls.get() + 1);
    let mut done: c_int = 0;
    while most == 0 || done.cast_unsigned() < most {
        let Some(cmd) = pair.pop() else { break };
        // SAFETY: the command's callback is sound by its submit's contract.
        unsafe { (cmd.cb)(cmd.arg, OK) };
        if pair.twice_next.replace(false) {
            // SAFETY: the fault this models: one command, two callbacks.
            unsafe { (cmd.cb)(cmd.arg, OK) };
        }
        done += 1;
    }
    done
}

macro_rules! flag {
    ($(#[$doc:meta])* $name:ident, $field:ident) => {
        $(#[$doc])*
        ///
        /// # Safety
        ///
        /// `p` is a live pair.
        pub unsafe extern "C" fn $name(p: *mut MockPair) {
            // SAFETY: as `mock_submit`'s.
            let pair = unsafe { &*p };
            pair.$field.set(true);
        }
    };
}

flag!(
    /// Resets the pair: the next submit ends every command out. It runs no callback itself.
    mock_reset,
    reset_pending
);
flag!(
    /// The next command is taken and never answered.
    mock_lose_next,
    lose_next
);
flag!(
    /// The next command polled is answered twice.
    mock_twice_next,
    twice_next
);
flag!(
    /// The next command completes inside its own submit.
    mock_inline_next,
    inline_next
);

/// Frees the pair: first the callback of every command still out, with `ABORTED`.
///
/// # Safety
///
/// `p` is a live pair, not used again.
pub unsafe extern "C" fn mock_free(p: *mut MockPair) {
    {
        // SAFETY: as `mock_submit`'s.
        let pair = unsafe { &*p };
        // SAFETY: each command's callback is sound by its submit's contract.
        unsafe { pair.abort_all() };
    }
    // SAFETY: `mock_alloc` made it with `Box`, and nothing references it now.
    drop(unsafe { Box::from_raw(p) });
}

/// A completion of the polled library.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Wc {
    /// The number the work was posted with.
    pub wr_id: u64,
    /// How it ended.
    pub status: c_int,
}

/// The polled library's queue: work goes in with a 64-bit `wr_id`, completions come out of a
/// queue the caller polls, and no callback exists.
pub struct MockWq {
    ring: [Cell<u64>; DEPTH],
    head: Cell<usize>,
    len: Cell<usize>,
    again: Cell<Option<u64>>,
}

/// Makes a queue.
///
/// # Safety
///
/// None.
pub unsafe extern "C" fn wq_create() -> *mut MockWq {
    Box::into_raw(Box::new(MockWq {
        ring: [const { Cell::new(0) }; DEPTH],
        head: Cell::new(0),
        len: Cell::new(0),
        again: Cell::new(None),
    }))
}

/// Posts work.
///
/// # Safety
///
/// `q` is a live queue.
#[inline(never)]
pub unsafe extern "C" fn wq_post(q: *mut MockWq, wr_id: u64) -> c_int {
    // SAFETY: a live queue by the contract.
    let wq = unsafe { &*q };
    if wq.len.get() == DEPTH {
        return ENOMEM;
    }
    let at = (wq.head.get() + wq.len.get()) % DEPTH;
    wq.ring[at].set(wr_id);
    wq.len.set(wq.len.get() + 1);
    OK
}

/// Copies out at most `most` completions; answers how many.
///
/// # Safety
///
/// `q` is a live queue and `wc` is valid for `most` writes.
#[inline(never)]
pub unsafe extern "C" fn wq_poll(q: *mut MockWq, most: c_int, wc: *mut Wc) -> c_int {
    // SAFETY: a live queue by the contract.
    let wq = unsafe { &*q };
    let most = usize::try_from(most).unwrap_or(0);
    let mut n = 0_usize;
    let put = |wr_id: u64, n: usize| {
        // SAFETY: `n < most`, and `wc` is valid for `most` writes.
        let at = unsafe { wc.add(n) };
        // SAFETY: as above.
        unsafe { at.write(Wc { wr_id, status: OK }) };
    };
    if most > 0
        && let Some(wr_id) = wq.again.take()
    {
        put(wr_id, n);
        n += 1;
    }
    while n < most && wq.len.get() > 0 {
        let at = wq.head.get();
        wq.head.set((at + 1) % DEPTH);
        wq.len.set(wq.len.get() - 1);
        put(wq.ring[at].get(), n);
        n += 1;
    }
    c_int::try_from(n).unwrap_or(c_int::MAX)
}

/// The fault: the next poll answers this `wr_id` once more.
///
/// # Safety
///
/// `q` is a live queue.
pub unsafe extern "C" fn wq_again(q: *mut MockWq, wr_id: u64) {
    // SAFETY: a live queue by the contract.
    let wq = unsafe { &*q };
    wq.again.set(Some(wr_id));
}

/// Destroys the queue. Work still out is dropped: its `wr_id` is never answered.
///
/// # Safety
///
/// `q` is a live queue, not used again.
pub unsafe extern "C" fn wq_destroy(q: *mut MockWq) {
    // SAFETY: `wq_create` made it with `Box`, and nothing references it now.
    drop(unsafe { Box::from_raw(q) });
}

/// Frees the pair and runs nothing: a test's clean-up after a deliberate leak.
///
/// # Safety
///
/// `p` is a live pair, not used again.
pub unsafe extern "C" fn mock_free_quiet(p: *mut MockPair) {
    // SAFETY: `mock_alloc` made it with `Box`, and nothing references it now.
    drop(unsafe { Box::from_raw(p) });
}
