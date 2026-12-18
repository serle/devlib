# devlib-doorbell

How a program tells a device that there is work in a queue: the queue's record and its doorbell,
written in the right order.

Many devices share a queue with the program in memory. The program writes a request, then a
**record** that says how far the queue is filled, then the **doorbell**, the one store that makes the
device look. The processor may let a later store be seen first, and the device would then read a
request that is not there yet. What prevents that differs with the kind of memory the doorbell is in,
so it is a type here:

| type | the doorbell is | the order is kept by |
|---|---|---|
| `Memory` | a word in ordinary memory | release stores |
| `WriteCombining` | a card's register, in memory the processor gathers writes for (x86-64) | release stores and store fences |

```rust
use devlib_doorbell::{Doorbell, Memory};

/// Says that the first `filled` slots hold work.
///
/// # Safety
///
/// Both pointers are the queue's own, aligned, and reached only by atomic accesses; the slots below
/// `filled` are written.
unsafe fn tell<D: Doorbell>(record: *mut u32, doorbell: *mut u64, filled: u32) {
    // SAFETY: the caller's contract.
    unsafe { D::record(record, filled) };
    // SAFETY: as above.
    unsafe { D::ring(doorbell, u64::from(filled)) };
}

fn main() {
    // a queue in this program's own memory, with no device behind it
    let (mut record, mut doorbell) = (0_u32, 0_u64);
    // SAFETY: both words are this function's, and no slot is read.
    unsafe { tell::<Memory>(&raw mut record, &raw mut doorbell, 3) };
    assert_eq!((record, doorbell), (3, 3));
}
```

## Who uses it

Most programs do not:
[`devlib-mlx5dv`](https://github.com/serle/devlib/tree/main/crates/devlib-mlx5dv) rings a ConnectX with it, and you call that. Use
it directly when you drive a queue of your own, from the processor or from code that runs on a
device: the crate is `no_std`, allocates nothing and depends on nothing. Another way of ringing is
another implementation of `Doorbell`.

Values are stored as they are given. If the device wants another byte order, convert them first.

Part of [`devlib`](https://github.com/serle/devlib). MIT or Apache-2.0, at your option.
