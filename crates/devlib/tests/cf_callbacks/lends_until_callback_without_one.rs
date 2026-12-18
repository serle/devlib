// A lease that ends at the row's callback needs the row to have one.
devlib::catalogue! {
    // SAFETY: never built: the block is refused first.
    unsafe library: Acme,
    file: "libacme.so.1",
    dispatchers: {
        Queue: { handle: abi::acme_queue, delivery: inline, thread: caller, at_destroy: runs, inside: [acme_submit] },
    },
    functions: {
        /// Submits.
        acme_submit: {
            signature: unsafe extern "C" fn(q: *mut abi::acme_queue, buf: *mut c_void, cb_fn: abi::acme_done, cb_arg: *mut c_void) -> c_int,
            fails: { code: negated_errno }, on: q, moves_ownership: true,
            calls_back: { with: cb_fn, context: cb_arg, times: once, runs_in: Queue },
            lends: { memory: [buf], until: calls_back, refused: handed_back },
            dispatches: Queue,
        },
        /// Polls.
        acme_poll: {
            signature: unsafe extern "C" fn(q: *mut abi::acme_queue) -> c_int,
            fails: never, on: q, moves_ownership: false,
            dispatches: Queue,
        },
        /// Counts.
        acme_count: {
            signature: unsafe extern "C" fn(q: *mut abi::acme_queue) -> c_int,
            fails: never, on: q, moves_ownership: false,
            lends: { memory: [], until: calls_back, refused: kept },
            dispatches: none,
        },
    },
}

fn main() {}
