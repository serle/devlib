# devlib-mlx5dv

A ConnectX's send and completion queues, written by your program itself, with no call into a library
on the way.

One of the crates of [`devlib`](https://github.com/serle/devlib), which opens a device's library while
the program runs, so that one binary works on a machine with the device and on one without.

libibverbs sends by a call into `libmlx5.so.1`, which writes the request into a queue in your memory
and rings the card. That library also says where the queue is (its direct interface, mlx5dv), so this
crate writes it: a post is a few dozen instructions, and a poll reads one byte.

You connect the pair with [`devlib-ibverbs`](https://github.com/serle/devlib/tree/main/crates/devlib-ibverbs), then hand it over:

```rust,no_run
use std::error::Error;

use devlib::Version;
use devlib_ibverbs::{self as verbs, Qp};
use devlib_mlx5dv::{Cq, Sq, Wqe, attach};
use worldports::World;

#[devlib::table(library = devlib_mlx5dv::Mlx5dv, requires("direct" = Version::node("MLX5_1.8")))]
struct Direct {
    mlx5dv_is_supported: _,
    mlx5dv_init_obj: _,
}

#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("direct" = Version::node("IBVERBS_1.1")))]
struct Verbs {
    ibv_query_qp: _,
    ibv_query_port: _,
}

/// Takes over a connected pair, whose sends alone complete on `done`.
fn take<W: World>(
    w: &W,
    pair: Qp<W>,
    done: verbs::Cq<W>,
) -> Result<(Sq<W>, Cq<W>), Box<dyn Error>> {
    let (direct, verbs) = (Direct::resolve(w)?, Verbs::resolve(w)?);
    Ok(attach(&direct, &verbs, pair, done).map_err(|e| e.into_parts().0)?)
}

/// Sends an order, and waits until the peer's card has it.
fn send<W: World>(
    sq: &mut Sq<W>,
    cq: &mut Cq<W>,
    order: &[u8; 32],
) -> Result<(), Box<dyn Error>> {
    // SAFETY: the request carries its bytes, so it names no memory; nothing else posts.
    unsafe { sq.post(&Wqe::send_inline(order).signalled()) }?;
    let done = loop {
        if let Some(done) = cq.poll() {
            break done;
        }
    };
    sq.retire(&done);
    match done.syndrome() {
        None => Ok(()),
        Some(why) => Err(format!("not sent: {why:?}").into()),
    }
}
# fn main() {}
```

## What has run

Between two cabled ports of a ConnectX-6 Lx with rdma-core 61: every kind of request, failures, and
both queues past their wrap. A 32-byte message took 1738 ns one way, the same as through libibverbs;
the post itself took 21 ns against 33. No other card has been tried. The requests of a reliable
connection are covered, and their completions; receives stay with libibverbs.

## Platform and licence

x86-64 Linux, kernel 7.0 or later; another target is a compile error. MIT or Apache-2.0, at your
option. The C types are transcribed from rdma-core's headers: see `NOTICE`.
