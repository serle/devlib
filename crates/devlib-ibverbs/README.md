# devlib-ibverbs

libibverbs, `libibverbs.so.1`, the library of RDMA network cards: cards that read and write another
machine's memory without its processor.

One of the crates of [`devlib`](https://github.com/serle/devlib), which opens a device's library while
the program runs, so that one binary works on a machine with the device and on one without.

```rust
use devlib::Version;
use worldports_host::Host;

#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("cards" = Version::node("IBVERBS_1.1")))]
struct Verbs {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
}

fn main() {
    let verbs = match Verbs::resolve(&Host) {
        Ok(verbs) => verbs,
        Err(why) => return println!("{why}"),
    };
    let mut cards = 0;
    // SAFETY: `cards` is valid for the write; the list is freed once, below.
    let list = unsafe { verbs.ibv_get_device_list(&raw mut cards) };
    println!("{cards} RDMA ports");
    if !list.is_null() {
        // SAFETY: the list is the one above, and is not used again.
        unsafe { verbs.always().ibv_free_device_list(list) };
    }
}
```

`always()` is for a call that ends something: it is made even in a test that refuses calls.

## What is in it

- `Device`, `Pd`, `Cq`, `Srq`, `CompChannel`: an open card and what is made on it. Each holds what it
  was made from, so the order in which you drop them does not matter.
- `Qp`: a queue pair, one end of a connection, joined to its peer by `Qp::connect`.
- `Mr`: memory the card may use, the processor's or a dma-buf from a GPU.
- `Mw`: a window on a registration, opened and shut for a peer.
- `Completions`: a completion queue that holds what you lent the card, and gives it back.
- The data path (`post_send`, `poll_cq` and the rest) is in the open card, not in the library: you
  read it once into a [second
  table](https://github.com/serle/devlib/blob/main/docs/guide/01-load-a-driver.md#functions-that-belong-to-one-device).

A whole connection is in the crate's documentation. [Share memory between
devices](https://github.com/serle/devlib/blob/main/docs/guide/03-share-memory.md) registers a GPU's memory.

## What has run

All of it on a ConnectX-6 Lx with rdma-core 61, with traffic between its two cabled ports. Not
offered: importing another process's objects.

## Platform and licence

x86-64 Linux, kernel 7.0 or later; another target is a compile error. MIT or Apache-2.0, at your
option. The C types are transcribed from rdma-core's headers: see `NOTICE`.
