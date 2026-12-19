# devlib

Typed Rust calls to the libraries that drive GPUs, network cards and NVMe drives. One binary uses the
devices a machine has, says clearly what is missing where it has none, and passes memory from one device
to another without a copy.

> **Status: 0.1, the first release,** taken from GitHub and not from crates.io. It runs on Linux 7.0 or
> later with Rust 1.100 or later, and its API may change in any 0.x release. [What has run](#status) says
> which libraries are proven on real hardware.

## Why it exists

`devlib` was born out of low-latency and high-performance computing, where a GPU, an RDMA card and an NVMe
drive work on the same data, and a copy through the host's memory is time lost. Each device comes with a C
library of its own, and the trouble lies between them:

- Does the program still start on a machine that has no GPU?
- Two crates need different versions of CUDA. Who finds out, and when?
- Can the network card write straight into the GPU's memory, and who frees that memory, and when?
- How is any of this tested on a laptop, or in CI?

**What your program gains:**

- **One binary for every machine.** A program that links `libcuda.so.1` does not start without it: the
  loader stops it before `main`. `devlib` opens each library while the program runs, so a missing one is
  an answer your code can act on.
- **One error, before the first call.** The library is absent, too old, lacks a function, or is there
  twice: each is a case of one type, the same for every library. Where a version is too old, it names the
  crate that asked for a newer one.
- **Memory that stays where it is.** What one library exports, another takes. Rust types hold the lifetimes,
  and give each piece back when it is dropped.
- **The vendor's own functions.** You call `cuInit` under its own name, with its signature checked against
  the vendor's header. Types of `devlib`'s own come in only where something has to be freed or shared, and
  a function it does not list you can add.
- **Tests with no device.** Device calls pass the same [two hooks](#a-device-call-is-a-call-like-any-other) as
  system calls, where a test can watch them or make them fail.

## Why it is possible

A device library is a file of functions. Opened while the program runs, it can be asked which version it
is and which functions it has, before any of them is called. `devlib` asks once, and keeps the answers in
a **table** that your program declares:

```text
   your program        the table you declare          the vendor's library
                      ┌───────────────────────┐
   Gpu::resolve(&w) ─►│ requires CUDA 12.2    │─────► libcuda.so.1     is it here? which version?
                      │ cuInit                │─────►   cuInit         is it there?
                      │ cuDeviceGetCount      │─────►   cuDeviceGetCount
                      └───────────┬───────────┘
                                  │
               all is there       │       something is not
                    ┌─────────────┴─────────────┐
                    ▼                           ▼
              gpu.cuInit(0)                 LoadError: what is missing, or too old
```

The `w` is the world, the machine that the program runs on: `Host` is the real one, and a test passes
another.

## With the device, and without

This program prices options on the GPU if there is one. The table is a struct that names the functions
it calls; `devlib` finds them.

```rust
use devlib::{LoadError, Version};
use devlib_cuda::abi::CUresult;
use worldports_host::Host;

/// The CUDA calls this program makes, and the CUDA version they need: 12.2.
#[devlib::table(library = devlib_cuda::Cuda, requires("pricing" = Version::number(12020)))]
struct Gpu {
    cuInit: _,
    cuDeviceGetCount: _,
}

fn main() {
    let gpu = match Gpu::resolve(&Host) {
        Ok(gpu) => gpu,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            return println!("no CUDA driver here: pricing on the CPU");
        }
        Err(why) => return println!("{why}: pricing on the CPU"),
    };
    let mut count = 0;
    // SAFETY: `cuInit` takes 0.
    let started = unsafe { gpu.cuInit(0) };
    // SAFETY: `count` is valid for the write.
    let counted = unsafe { gpu.cuDeviceGetCount(&raw mut count) };
    if (started, counted) == (CUresult::SUCCESS, CUresult::SUCCESS) && count > 0 {
        println!("{count} GPU: pricing the SPX chain on it");
    } else {
        println!("a CUDA driver and no GPU: pricing on the CPU");
    }
}
```

The same binary, run on a machine with an RTX A1000, and again where `libcuda.so.1` cannot be
found:

```text
1 GPU: pricing the SPX chain on it
```

```text
no CUDA driver here: pricing on the CPU
```

Ask for CUDA 14.0 in the table, which that driver is too old for, and it names what asked: the row
`pricing`, in the crate `pricer`.

```text
Cuda: found 13000, required 14000, set by pricing (pricer): pricing on the CPU
```

What happened in `resolve`:

- The driver was opened, its version read and compared, and both functions looked up, once. Every
  later `resolve` returns the same table, or the same refusal.
- `Host` is the real machine. Every call names the machine it runs on, called its **world**, so a
  test can pass a simulated one.
- `_` takes each function's C signature from `devlib-cuda`, where it is checked against NVIDIA's
  header. The calls stay `unsafe`: they are still C.
- The table lives as long as the program, and any thread may use it.

## One memory, two devices

An RDMA card moves data between machines without the processor. Here it is given a GPU's memory
directly: the GPU exports 2 MiB as a **dma-buf** (a file descriptor the kernel keeps for a piece
of device memory), and the card registers that same memory. A peer can then write into the GPU,
and nothing passes through this machine's RAM.

```rust,no_run
use std::{error::Error, io};

use devlib::Version;
use devlib_cuda::{Context, Location, VmmAllocation, VmmSpec};
use devlib_ibverbs::{Mr, MrSpec, Pd, Range, abi::ibv_access_flags as Access};
use worldports::LendFd;
use worldports_host::Host;

#[devlib::table(library = devlib_cuda::Cuda, requires("share" = Version::number(11070)))]
struct Gpu {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceGetUuid_v2: _,
    cuDeviceGetAttribute: _,
    cuDevicePrimaryCtxRetain: _,
    cuDevicePrimaryCtxRelease_v2: _,
    cuCtxPushCurrent_v2: _,
    cuCtxPopCurrent_v2: _,
    cuMemGetAllocationGranularity: _,
    cuMemAddressReserve: _,
    cuMemAddressFree: _,
    cuMemCreate: _,
    cuMemRelease: _,
    cuMemMap: _,
    cuMemUnmap: _,
    cuMemSetAccess: _,
    cuMemGetHandleForAddressRange: _,
}

#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("share" = Version::node("IBVERBS_1.12")))]
struct Card {
    ibv_get_device_list: _,
    ibv_free_device_list: _,
    ibv_get_device_name: _,
    ibv_open_device: _,
    ibv_close_device: _,
    ibv_alloc_pd: _,
    ibv_dealloc_pd: _,
    ibv_reg_mr: _,
    ibv_reg_mr_iova2: Option<_>,
    ibv_reg_dmabuf_mr: _,
    ibv_dereg_mr: _,
}

fn main() -> Result<(), Box<dyn Error>> {
    let (gpu, card) = (Gpu::resolve(&Host)?, Card::resolve(&Host)?);

    // 2 MiB on the first GPU, which other devices may reach.
    let context = Context::primary(&gpu, 0)?;
    let spec = VmmSpec { size: 2 << 20, location: Location::Device, exportable: false, rdma: true };
    let quotes = VmmAllocation::new(&gpu, &context, spec)?;
    let shared = quotes.export_dma_buf(&gpu)?;

    // The same 2 MiB, registered with the card.
    let domain = Pd::open(&card, "mlx5_0")?;
    let range = Range::Dmabuf { fd: shared.lend_fd()?, offset: 0, len: shared.size() };
    let access = Access::LOCAL_WRITE | Access::REMOTE_WRITE;
    let spec = MrSpec { pd: &domain, range, access, iova: None };
    // SAFETY: `quotes` is dropped after `region`.
    let region: Mr<Host> = unsafe { Mr::register(&card, spec) }.map_err(io::Error::from)?;

    println!("the card reaches {} bytes of GPU memory", region.len());
    Ok(())
}
```

```text
the card reaches 2097152 bytes of GPU memory
```

That run was with an RTX A1000 and a ConnectX-6 Lx, whose name stood in place of `mlx5_0`. Each
value frees its own part when it is dropped, and holds what it was made from: the region its
domain, the memory its context. A GPU whose driver exports no dma-buf answers so, in
`export_dma_buf`'s error.

[Share memory between
devices](https://github.com/serle/devlib/blob/main/docs/guide/03-share-memory.md) shows the other
pairs, and who may write when.

## A device call is a call like any other

[`worldports`](https://github.com/serle/worldports) puts two hooks around every call that a program makes to
its machine: `enter` before it and `leave` after it. `devlib` plugs the device libraries into the same place,
so `cuInit` is announced just as a file's `write` is:

```text
   w.fs().write(..)   ─┐                                    ┌─► the kernel
   gpu.cuInit(0)      ─┼─► enter(call) ─► the call itself ──┼─► libcuda.so.1
   card.ibv_reg_mr(..)─┘       │                │           └─► libibverbs.so.1
                               │                ▼
                               │           leave(call, how it ended)
                               └─► or refuse it: the call is not made, and answers an error of its own
```

On `Host` both hooks are empty. Another world can use them to record each call, to count it, to time it or to
make it fail, and one observer sees system calls and device calls in the order they were made. Here a test
tells a program that the machine has a CUDA driver and no card:

<!-- quoted from docs/guide/04-test-without-hardware.md, which runs it -->
```rust,ignore
let watch = Watch::family("cuda");
let cardless = observed! { observer: watch.clone(), loader: driver() };
watch.refuse_next("cuda.cuInit", "NO_DEVICE");
assert_eq!(choose(&cardless), Ok(Pricer::Cpu));
assert_eq!(watch.of("cuda.cuInit"), Seen::REFUSED); // told of, and never made
```

A call can also carry a name of your program's own, a *site*: `gpu.at(sites::CONTEXT)` labels the call made
through it, so that a test can aim at that one and leave the others alone.

This holds for every function that a `devlib` crate lists. One whose signature you write yourself is called
directly, and no hook sees it.

## One pattern for every device

CUDA, DPDK and libbpf have little in common. Each has its own way to say its version, to report a failure
and to hand out its functions. `devlib` puts those differences in a declaration, so the code around them is
the same for every device. This is all it takes to open libbpf:

<!-- quoted from crates/devlib-bpf/src/library.rs -->
```rust,ignore
library! {
    /// libbpf, `libbpf.so.1`.
    name: Bpf,
    sonames: ["libbpf.so.1"],
    version: {
        functions: ["libbpf_major_version", "libbpf_minor_version"],
        read: major_minor,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: minimum,
    resolve: dlvsym,
    // `LIBBPF_1.2.0` came in release 1.2: a release floor covers a node.
    nodes: named_by_release,
    // ABI 1, the soname's
    requires: [{ capability: "bpf:abi", required: { release: "1.0" } }],
}
```

A new device is added in steps, and each is useful without the next:

| you write | and every program gets |
|---|---|
| **a declaration**, as above | the library opened once, its version checked, and the same `LoadError` as every other |
| **a catalogue**: each function's signature, and how it can fail | `_` in a table, signatures compared with the vendor's header, and `enter` and `leave` around each call |
| **owning types**, for what the library creates | memory, queues and contexts that free themselves, and that other devices can take |

So whoever has used one device through `devlib` knows how to open the next, how to handle its absence and how
to test the code around it. A vendor's new library fits the same pattern.

The declaration goes into this repository and not into yours, because a program may hold only one for each
library. [Add a driver](https://github.com/serle/devlib/blob/main/docs/guide/05-add-a-driver.md) has every
step, and says what belongs here.

## Three repositories

Each answers one question, and knows nothing of the ones below it in this table:

| | Its question | What it holds | You depend on it |
|---|---|---|---|
| [worldports](https://github.com/serle/worldports) | what can a program ask of a machine? | the `World` trait and its parts, and `Host`, the real machine | in production |
| devlib | how does a program talk to a device? | typed calls to the device libraries, made through a world | in production, if you use devices |
| [cleantest](https://github.com/serle/cleantest) | what if the machine answered differently? | a simulated machine with simulated cards, and its faults | in tests only |

```text
                     your program
                      │        │
                      │        ▼
                      │      devlib          typed calls to the libraries that drive devices
                      ▼        ▼
                     worldports              what may be asked of a machine: the `World` trait
                      ▲        ▲
                      │        │             who answers
          production  │        │  tests
                    Host     cleantest
               real kernel,  simulated machine,
               real cards    simulated cards
```

`devlib` does not know which of the two answers it, so the code you test is the code you ship. Its own
test helpers are enough for a missing driver, a wrong version or a call that fails ([test without
hardware](https://github.com/serle/devlib/blob/main/docs/guide/04-test-without-hardware.md)). For cards
that keep state, and for machines joined by a network, use cleantest.

## Install

Take `devlib`, one crate for each library you call, and `worldports` for the world. Your `Cargo.lock`
holds the commit:

```toml
[dependencies]
devlib = { git = "https://github.com/serle/devlib" }
devlib-cuda = { git = "https://github.com/serle/devlib" }
worldports = { git = "https://github.com/serle/worldports" }
worldports-host = { git = "https://github.com/serle/worldports" }
```

Nothing is linked, so this builds on a machine without the driver, and without its headers.

| crate | library | what it has beyond the calls |
|---|---|---|
| [`devlib-cuda`](https://github.com/serle/devlib/tree/main/crates/devlib-cuda) | NVIDIA's CUDA driver | contexts, device memory that exports, events, streams |
| [`devlib-nvml`](https://github.com/serle/devlib/tree/main/crates/devlib-nvml) | NVIDIA's management library | how much of a GPU other devices can still reach |
| [`devlib-vulkan`](https://github.com/serle/devlib/tree/main/crates/devlib-vulkan) | the Vulkan loader | devices, memory, images and semaphores that export and import |
| [`devlib-ibverbs`](https://github.com/serle/devlib/tree/main/crates/devlib-ibverbs) | libibverbs, for RDMA cards | registrations, queues, connections |
| [`devlib-mlx5dv`](https://github.com/serle/devlib/tree/main/crates/devlib-mlx5dv) | libmlx5's direct interface | a ConnectX's queues driven without a library call |
| [`devlib-dpdk`](https://github.com/serle/devlib/tree/main/crates/devlib-dpdk) | DPDK 25.11, for network cards | packet pools, ports, bursts |
| [`devlib-spdk`](https://github.com/serle/devlib/tree/main/crates/devlib-spdk) | SPDK 26.01, for NVMe drives | controllers, queue pairs, block devices |
| [`devlib-bpf`](https://github.com/serle/devlib/tree/main/crates/devlib-bpf) | libbpf | loaded objects, attached programs, maps |
| [`devlib-wayland`](https://github.com/serle/devlib/tree/main/crates/devlib-wayland) | none: it speaks the protocol | windows that show GPU memory |
| `devlib-doca`, `devlib-efvi`, `devlib-nvshmem`, `devlib-opae`, `devlib-xrt` | DOCA, ef_vi, NVSHMEM, OPAE, XRT | nothing: the library is opened and its version read |

A function a crate does not list can still go in your table: you write its signature yourself, as
[the guide shows](https://github.com/serle/devlib/blob/main/docs/guide/01-load-a-driver.md#a-function-the-crate-does-not-list).

## When something is wrong

Every `resolve` answers the same error type:

| `LoadError` | what it means | what to do |
|---|---|---|
| `NotOffered`, no symbol | the library is not on this machine | run without the device |
| `NotOffered`, with a symbol | the library is there and lacks that function | reinstall it |
| `DriverTooOld` | it is older than a table in the program requires | upgrade it; the error names the crate that asked |
| `Mismatch` | another release line, or a second copy of it | keep the one copy it names |
| `CallFailed` | the library failed as it was asked its version | read the code it carries |
| `NotYet` | another thread is opening it at this moment | ask again, or use `resolve_by` with a deadline |

Two crates in one program may ask for different versions of one library. There is one copy and
one check, against the higher. `devlib::report` prints all of it for an operator: what was found,
what is required, and by whom. Both are in [errors and
refusals](https://github.com/serle/devlib/blob/main/docs/guide/02-errors-and-refusals.md).

## Status

| library | on real hardware |
|---|---|
| CUDA, NVML | run on an RTX A1000, driver 580 |
| Vulkan | run on the same card, and on Mesa's software driver |
| libibverbs, mlx5dv | run on a ConnectX-6 Lx: traffic between two cabled ports |
| DPDK | run on a cabled port, and on its software ports |
| SPDK | run on an NVMe drive, and over RDMA and TCP to SPDK's own target |
| libbpf | run on a virtual Ethernet pair; not yet on a physical card |
| Wayland | run against one compositor, cosmic-comp |
| DOCA, ef_vi, NVSHMEM, OPAE, XRT | **unproven**: no real copy of the library has been opened |

All on one x86-64 machine. A version or a card not named here has not been tried. 

## Documents

- The guide, five pages: [load a
  driver](https://github.com/serle/devlib/blob/main/docs/guide/01-load-a-driver.md), [errors and
  refusals](https://github.com/serle/devlib/blob/main/docs/guide/02-errors-and-refusals.md),
  [share memory between
  devices](https://github.com/serle/devlib/blob/main/docs/guide/03-share-memory.md), [test
  without
  hardware](https://github.com/serle/devlib/blob/main/docs/guide/04-test-without-hardware.md),
  [add a driver](https://github.com/serle/devlib/blob/main/docs/guide/05-add-a-driver.md).
- The reference is the crates' own documentation: `cargo doc --open`. `devlib::table`,
  `devlib::library` and `devlib::catalogue` list every key, and `devlib::lease` has the rules of
  lending.

## Licence

MIT or Apache-2.0, at your option. Crates that carry a vendor's C types say so in their `NOTICE`.
