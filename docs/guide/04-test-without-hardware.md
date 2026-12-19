# Test without hardware

How to test code that calls a device library on a machine with no device: the missing driver, the
wrong version, the call that fails.

## The place where a test comes in

Every verb of `devlib` takes the machine it runs on, the **world**: `resolve(&w)`, `open(&w)`,
`report(&w)`. The trait is `World`, from
[`worldports`](https://github.com/serle/worldports), and `Host` is the real machine. Any other
world can stand in its place, and two things then go through it:

```text
 your code, over any W: World
    │
    ├─ opening: which libraries are there, and what is in them ─► the world's loader
    │
    └─ each call: cuda.cuInit, ibverbs.ibv_reg_mr … ────────────► the world is told, and may refuse
```

So write your code over `W: World` and pass `&Host` in `main`. On `Host` nothing watches: a call
goes straight through the table.

The tests below use two small helpers from `devlib`'s feature `test_util`, as development
dependencies:

```toml
[dev-dependencies]
devlib = { git = "https://github.com/serle/devlib", features = ["test_util"] }
worldports-host = { git = "https://github.com/serle/worldports", features = ["test_util"] }
```

## Three tests that need no GPU

The code under test picks where to price. The first test gives it a machine with no libraries, the
second a driver made of Rust functions, and the third makes one call of that driver fail.

```rust
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};

use devlib::test_util::{Seen, TableLoader, Watch};
use devlib::{LoadError, Version};
use devlib_cuda::abi::CUresult;
use worldports::World;
use worldports_host::{observed, parts};

#[devlib::table(library = devlib_cuda::Cuda, requires("pricing" = Version::number(12020)))]
struct Gpu {
    cuInit: _,
}

#[derive(Debug, PartialEq)]
enum Pricer {
    Gpu,
    Cpu,
}

/// The code under test.
fn choose(w: &impl World) -> Result<Pricer, LoadError> {
    match Gpu::resolve(w) {
        // SAFETY: `cuInit` takes 0.
        Ok(gpu) if unsafe { gpu.cuInit(0) } == CUresult::SUCCESS => Ok(Pricer::Gpu),
        Ok(_) | Err(LoadError::NotOffered { symbol: None, .. }) => Ok(Pricer::Cpu),
        Err(why) => Err(why),
    }
}

// The stand-in driver: what `devlib` asks it on opening, and the one function called.
unsafe extern "C" fn version(out: *mut c_int) -> c_int {
    // SAFETY: the caller passes a live integer.
    unsafe { out.write(13000) };
    0
}
unsafe extern "C" fn init(_flags: c_uint) -> c_int {
    0
}
unsafe extern "C" fn get_proc_address(
    name: *const c_char,
    out: *mut *mut c_void,
    _version: c_int,
    _flags: u64,
    status: *mut c_int,
) -> c_int {
    // SAFETY: the caller passes a C string.
    if unsafe { CStr::from_ptr(name) } != c"cuInit" {
        return 500; // CUDA_ERROR_NOT_FOUND
    }
    // SAFETY: the caller passes two live places to write.
    unsafe { (out.write(init as *mut c_void), status.write(0)) };
    0
}

fn driver() -> TableLoader {
    let exports = [
        (c"cuDriverGetVersion", version as *const c_void),
        (c"cuGetProcAddress_v2", get_proc_address as *const c_void),
        (c"cuInit", init as *const c_void),
    ];
    // SAFETY: each function has the signature its name has in `cuda.h`.
    unsafe { TableLoader::new().library(c"libcuda.so.1", &exports) }
}

fn main() {
    // 1. No library on the machine.
    let bare = parts! { loader: TableLoader::new() };
    assert_eq!(choose(&bare), Ok(Pricer::Cpu));

    // 2. A driver that works.
    let equipped = parts! { loader: driver() };
    assert_eq!(choose(&equipped), Ok(Pricer::Gpu));

    // 3. The same driver, whose `cuInit` finds no card.
    let watch = Watch::family("cuda");
    let cardless = observed! { observer: watch.clone(), loader: driver() };
    watch.refuse_next("cuda.cuInit", "NO_DEVICE");
    assert_eq!(choose(&cardless), Ok(Pricer::Cpu));
    assert_eq!(watch.of("cuda.cuInit"), Seen::REFUSED); // told of, and never made
}
```

- Each world keeps its own opened libraries, so the three do not disturb each other in one process.
- `refuse_next` takes a call's name, its family and its C name, and one of the failures the crate
  lists for it. A failure the crate does not list for that call is not accepted.
- The same `Watch` works over the real library: leave `loader:` out, and the GPU's own `cuInit` is
  refused once. That is how to test what your code undoes when its fifth call fails.

## A whole simulated device

A stand-in made by hand serves for a few calls. It does not hold memory, run a queue or deliver a
packet. [`cleantest`](https://github.com/serle/cleantest), a separate project, simulates the drivers of
this repository as a world: CUDA, NVML, libibverbs, mlx5dv, DPDK, SPDK, libbpf, Vulkan and Wayland. Code
that takes its world, as above, is ready for it.

## On a machine that has the device

Let a test over the real library pass where the library is absent, and fail on any other refusal.
Otherwise a broken driver looks the same as none:

```rust
use devlib::{LoadError, Version};
use worldports_host::Host;

#[devlib::table(library = devlib_cuda::Cuda, requires("pricing" = Version::number(12020)))]
struct Gpu {
    cuInit: _,
}

// with #[test] on it, in your crate
fn the_driver_serves_this_crate() {
    match Gpu::resolve(&Host) {
        Err(LoadError::NotOffered { symbol: None, .. }) => eprintln!("skipped: no CUDA driver"),
        other => drop(other.expect("the installed driver serves this crate")),
    }
}

fn main() {
    the_driver_serves_this_crate();
}
```

Next: [add a driver](https://github.com/serle/devlib/blob/main/docs/guide/05-add-a-driver.md).
