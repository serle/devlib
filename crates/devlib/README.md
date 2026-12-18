# devlib

Opens the driver libraries of devices while a program runs, so that one binary works on a machine
with the device and on one without.

This is the core. It knows no library itself: each is a crate of its own, such as
[`devlib-cuda`](https://github.com/serle/devlib/tree/main/crates/devlib-cuda). You depend on the core and on one crate for each
library you call. The [repository's README](https://github.com/serle/devlib#readme) is the place to start.

```rust
use devlib::{LoadError, Version};
use worldports_host::Host;

/// The functions this program calls, and the version of CUDA they need: 12.2.
#[devlib::table(library = devlib_cuda::Cuda, requires("pricing" = Version::number(12020)))]
struct Gpu {
    cuInit: _,
}

fn main() {
    match Gpu::resolve(&Host) {
        // SAFETY: `cuInit` takes 0.
        Ok(gpu) => println!("the driver answers {:?}", unsafe { gpu.cuInit(0) }),
        Err(LoadError::NotOffered { symbol: None, .. }) => println!("no CUDA driver here"),
        Err(why) => println!("{why}"),
    }
}
```

## What is in it

- `#[devlib::table]`: the functions you call, and the version they need, as a struct.
- `LoadError`: the one answer to everything that can be missing.
- `report` and `status`: what was found, for an operator.
- `lease`: memory lent to a device until it says it is done.
- `Version`, `Binding`, `Requirement`: a version, an open library, and who asked for what.
- For the authors of a library's crate: `library!`, `catalogue!`, `abi!`, `decl` and `handover`.

| feature | what it adds |
|---|---|
| `firmware` | `Device`: a network card's firmware, checked against what a driver asks of it |
| `ledger` | the lease counters in a release build; a debug build always has them |
| `test_util` | stand-in libraries and a watcher of calls, for tests only |

None is on by default. The guide's [first
page](https://github.com/serle/devlib/blob/main/docs/guide/01-load-a-driver.md) explains tables; its
[fourth](https://github.com/serle/devlib/blob/main/docs/guide/04-test-without-hardware.md), tests.

## Platform and licence

Linux, kernel 7.0 or later, with the dynamic loader: another system, or a static musl target, is a
compile error. MIT or Apache-2.0, at your option.
