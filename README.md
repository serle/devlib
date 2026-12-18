# devlib

One Rust binary that uses a GPU, an RDMA card or an NVMe drive where the machine has one, and
says clearly what is missing where it does not.

A program that links a vendor's library, such as NVIDIA's `libcuda.so.1`, does not start on a
machine without it: the loader stops it before `main`. `devlib` opens the library while the
program runs instead. Opening one by hand takes a few lines of `dlopen`; what takes longer is
everything around it: which version of the library your calls need, a symbol that is not there, a
second copy already in the process, two crates that want different versions. `devlib` answers each
of those with one typed error, the same for every library, before your first call.

The libraries also share memory. What one exports (a piece of GPU memory) another takes (a
network card), with no copy in between and the lifetimes held by Rust types.

> **Status.** Not on crates.io yet: the first release follows that of
> [`worldports`](https://github.com/serle/worldports) 0.4, which `devlib` is built on.
> [What has run](#status) says which libraries are proven on real hardware. Linux 7.0 or later
> only.

## Who this is for

- **You call a device library and your program must also run without it.** Start with the next
  section.
- **You move data between devices** and want it to stay where it is: [one memory, two
  devices](#one-memory-two-devices).
- **You want to test such code on a laptop:** [test without
  hardware](https://github.com/serle/devlib/blob/main/docs/guide/04-test-without-hardware.md).
- **You need a library `devlib` does not know:** [add a
  driver](https://github.com/serle/devlib/blob/main/docs/guide/05-add-a-driver.md).

## With the device, and without

This program prices options on the GPU if there is one. You name the functions you call in a
struct, the **table**; `devlib` finds them.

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

## Install

Take `devlib`, one crate for each library you call, and `worldports` for the world. Until the
first release, take them from GitHub; your `Cargo.lock` holds the commit, and calls still change:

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

All on one x86-64 machine. A version or a card not named here has not been tried. The API may
change in any release before 1.0.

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
