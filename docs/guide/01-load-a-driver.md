# Load a driver

How a program finds a device library while it runs, gets the functions it calls, and learns at
once if the library cannot serve it.

## The idea

Linux programs find shared libraries by a name that carries the version of their binary
interface, the **soname**: `libcuda.so.1`, `libibverbs.so.1`. Linked the ordinary way, the
soname is written into your binary and must be found before `main` runs. `devlib` asks for it
later, when your program first needs it, so a missing library is an answer and not a failed start.

You write down two things: the functions you call, and the version of the library your calls were
written for.

```rust
use devlib::{LoadError, Version};
use worldports::World;
use worldports_host::Host;

/// This crate's table of the CUDA driver: the functions it calls.
#[devlib::table(
    library = devlib_cuda::Cuda,
    requires("free-memory" = Version::number(12020)),
)]
struct Gpu {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceTotalMem_v2: _,
}

/// The size of the first GPU's memory, or `None` if the driver refuses.
fn gpu_memory(w: &impl World) -> Result<Option<usize>, LoadError> {
    let gpu = Gpu::resolve(w)?;
    let (mut device, mut bytes) = (devlib_cuda::abi::CUdevice(0), 0);
    // SAFETY: `cuInit` takes 0.
    let ok = unsafe { gpu.cuInit(0) }.ok()
        // SAFETY: `device` is valid for the write.
        .and_then(|()| unsafe { gpu.cuDeviceGet(&raw mut device, 0) }.ok())
        // SAFETY: `bytes` is valid for the write, and the driver answered `device`.
        .and_then(|()| unsafe { gpu.cuDeviceTotalMem_v2(&raw mut bytes, device) }.ok());
    Ok(ok.ok().map(|()| bytes))
}

fn main() {
    match gpu_memory(&Host) {
        Ok(Some(bytes)) => println!("{} MiB on the GPU", bytes >> 20),
        Ok(None) => println!("the driver is here, and no GPU answers"),
        Err(why) => println!("{why}"),
    }
}
```

```text
7833 MiB on the GPU
```

## The parts of a table

| you write | what it says |
|---|---|
| `library = devlib_cuda::Cuda` | which library; the type comes from that library's crate |
| `requires("free-memory" = …)` | a **row**: a short name for what you need, and the version it needs |
| `cuInit: _` | a function, by its C name; the crate knows its signature |
| `name: Option<_>` | a function newer than your row: `None` where the library lacks it |

A function without `Option` must be covered by the row, or the table does not compile: you cannot
ask for version 11 and call something new in 12. The highest row in the whole program is the
library's **floor**, the oldest version the program accepts.

The shape of a version is the library's own, and a row of another shape does not compile:

| library | a row looks like |
|---|---|
| CUDA | `Version::number(12020)`, for 12.2 |
| libibverbs, mlx5dv | `Version::node("IBVERBS_1.12")`, a label each function carries; or `Version::release("44")` of rdma-core |
| the others | `Version::release("25.11")` |

## What the first call does

```text
 Gpu::resolve(&w)
   ├─ is libcuda.so.1 in the process already?  yes: use that copy
   │                                           no: open it ───► not on this machine: NotOffered
   ├─ read its version ───────────────────────► below the floor: DriverTooOld
   ├─ look up every function of the table ────► one is missing: NotOffered, naming it
   └─ keep the result: the table, or the refusal
```

- **All or nothing.** A table you hold is complete. A function cannot turn out to be missing in
  the middle of a run.
- **Once.** Later calls return the kept result. In a loop, hold the table: a call through it is
  one indirect call, as a call into a linked library is.
- **One copy.** If something else in the process loaded the library, or it was linked in and its
  symbols are visible, that copy is used, so you see the state it already has.
- **Never closed.** The library stays for the life of the process, so a table cannot outlive it.

`resolve` does not wait. If another thread is opening the same library at that moment it answers
`NotYet`; `resolve_by` waits for it, until a deadline:

```rust
use std::time::Duration;

use devlib::{LoadError, Version};
use worldports::{Clock, World};
use worldports_host::Host;

#[devlib::table(library = devlib_cuda::Cuda, requires("start" = Version::number(12020)))]
struct Gpu {
    cuInit: _,
}

fn start(w: &impl World) -> Result<(), LoadError> {
    let gpu = Gpu::resolve_by(w, w.clock().now() + Duration::from_secs(5))?;
    // SAFETY: `cuInit` takes 0.
    println!("{:?}", unsafe { gpu.cuInit(0) });
    Ok(())
}

if let Err(why) = start(&Host) {
    println!("{why}");
}
```

## A function the crate does not list

Give it a table of its own and write the signature from the vendor's header. A CUDA function also
says the version it appeared in (`since`), because CUDA keeps several functions under one name and
hands out the one of the version asked for. A libibverbs function says its label in the same way,
`#[devlib(node = "IBVERBS_1.1")]`. The other libraries need neither.

```rust
use std::ffi::c_int;

use devlib::Version;
use worldports_host::Host;

#[devlib::table(library = devlib_cuda::Cuda, requires("count" = Version::number(12020)))]
struct Count {
    #[devlib(since = Version::number(2000))]
    cuDeviceGetCount: unsafe extern "C" fn(*mut c_int) -> c_int,
}

if let Ok(gpu) = Count::resolve(&Host) {
    let mut count = 0;
    // SAFETY: the signature is `cuda.h`'s, and `count` is valid for the write.
    let code = unsafe { (gpu.cuDeviceGetCount)(&raw mut count) };
    println!("{code}: {count}");
}
```

Nothing checks such a signature against the header, so a wrong one is undefined behaviour. The
five unproven crates (DOCA, ef_vi, NVSHMEM, OPAE, XRT) list no function at all: every table over
them is written this way, except OPAE's, which can only be opened and reported.

## Functions that belong to one device

Vulkan answers some functions per device, and libibverbs keeps its fastest ones in the open
device. They go in a second table, marked `per_handle` and read from that device:

```rust,no_run
use devlib::Version;
use devlib_ibverbs::{Device, abi};

#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma" = Version::node("IBVERBS_1.1")))]
struct Verbs {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
}

/// What the running program calls most: send, and look for what has ended.
#[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
struct Fast {
    post_send: _,
    poll_cq: _,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let verbs = Verbs::resolve(&worldports_host::Host)?;
    let card = Device::open(&verbs, "mlx5_0")?;
    // SAFETY: the card is open, and is dropped after the table.
    let fast = unsafe { verbs.resolve_for::<Fast>(card.context().as_ptr()) }?;
    // the running program calls fast.post_send(..) and fast.poll_cq(..)
    let _ = fast;
    Ok(())
}
```

## Leave the opening to devlib

A crate that calls `dlopen` itself brings back what this page removed: a second copy, a second
version check, or none. Ban it in your `clippy.toml`. The last six are the doors of `worldports`'
loader, for a crate that is handed a world:

```toml
disallowed-methods = [
  { path = "libc::dlopen", reason = "devlib opens libraries" },
  { path = "libc::dlmopen", reason = "devlib opens libraries" },
  { path = "libc::dlsym", reason = "devlib looks symbols up" },
  { path = "libc::dlvsym", reason = "devlib looks symbols up" },
  { path = "libloading::Library::new", reason = "devlib opens libraries" },
  { path = "worldports::Loader::open", reason = "devlib opens libraries" },
  { path = "worldports::Loader::open_set", reason = "devlib opens libraries" },
  { path = "worldports::Loader::symbol", reason = "devlib looks symbols up" },
  { path = "worldports::Loader::versioned_symbol", reason = "devlib looks symbols up" },
  { path = "worldports::Loader::global_symbol", reason = "devlib looks symbols up" },
  { path = "worldports::Loader::global_versioned_symbol", reason = "devlib looks symbols up" },
]
```

Next: [errors and refusals](https://github.com/serle/devlib/blob/main/docs/guide/02-errors-and-refusals.md).
