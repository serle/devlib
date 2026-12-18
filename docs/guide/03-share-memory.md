# Share memory between devices

How memory made through one library is used through another, without a copy, and how to keep it
alive and consistent while both use it.

## The idea

Each library knows only its own memory. What carries memory across is a **file descriptor**, the
kernel's handle on it: one library exports its memory as a descriptor, the other imports that. There
are two kinds:

- a **dma-buf**, which other drivers can take: between a GPU and a network card, or a GPU and the
  desktop;
- an **opaque descriptor**, which only the driver that made it can read: between CUDA and Vulkan on
  one NVIDIA card.

They have different types, so one cannot be passed for the other.

| from | to | by | example |
|---|---|---|---|
| CUDA | an RDMA card | `VmmAllocation::export_dma_buf`, `Mr::register` | [the README](https://github.com/serle/devlib/blob/main/README.md#one-memory-two-devices) |
| Vulkan | CUDA | `Memory::export_opaque_fd`, `ExternalMemory::import_opaque_fd` | below |
| Vulkan | another Vulkan device | `Memory::export_dma_buf`, `Memory::import_dma_buf` | [`devlib-vulkan`](https://github.com/serle/devlib/tree/main/crates/devlib-vulkan) |
| Vulkan | a window on the desktop | `Memory::export_dma_buf`, `Compositor::import_by` | [`devlib-wayland`](https://github.com/serle/devlib/tree/main/crates/devlib-wayland) |
| CUDA | CUDA in another process | `VmmAllocation::export_opaque_fd`, `import_opaque_fd` | [`devlib-cuda`](https://github.com/serle/devlib/tree/main/crates/devlib-cuda) |

Not every device offers every pair. Where one does not, the export or the import answers an error,
and a descriptor you passed in comes back with it.

## Vulkan's memory, written by CUDA

A renderer holds a buffer in Vulkan; a pricer fills it with CUDA. Both run on the same GPU, so the
program first finds the Vulkan device that is CUDA's, by its UUID.

```rust,no_run
use std::error::Error;

use devlib::Version;
use devlib_cuda::{Context, ExternalMemory, ExternalSpec};
use devlib_vulkan::{
    BufferUse, Device, DeviceSpec, Exports, Extensions, Instance, InstanceSpec, Memory, MemorySpec,
    PhysicalDevice, Properties, QueueAsk, Refusal, Select, Uuid,
};
use worldports_host::Host;

#[devlib::table(library = devlib_vulkan::Vulkan)]
struct Renderer {
    vkCreateInstance: _,
}

#[devlib::table(library = devlib_cuda::Cuda, requires("import" = Version::number(11070)))]
struct Pricer {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceGetUuid_v2: _,
    cuDeviceGetAttribute: _,
    cuDevicePrimaryCtxRetain: _,
    cuDevicePrimaryCtxRelease_v2: _,
    cuCtxPushCurrent_v2: _,
    cuCtxPopCurrent_v2: _,
    cuImportExternalMemory: _,
    cuExternalMemoryGetMappedBuffer: _,
    cuDestroyExternalMemory: _,
    cuMemFree_v2: _,
    cuMemcpyHtoD_v2: _,
    cuCtxSynchronize: _,
}

const SIZE: u64 = 2 << 20;

fn main() -> Result<(), Box<dyn Error>> {
    let (vulkan, cuda) = (Renderer::resolve(&Host)?, Pricer::resolve(&Host)?);
    let context = Context::primary(&cuda, 0)?;

    // The same card, in Vulkan.
    let instance = Instance::new(&vulkan, InstanceSpec::default())?;
    let card = PhysicalDevice::select(&instance, Select::Uuid(Uuid(context.uuid().0)))?;
    let spec = DeviceSpec {
        queues: &[QueueAsk { family: 0, count: 1 }],
        extensions: Extensions { memory_fd: true, ..Extensions::default() },
        ..DeviceSpec::default()
    };
    let device = Device::new(&card, spec).map_err(Refusal::from)?;

    // Memory Vulkan can export, and this program can read.
    let exports = Exports::OPAQUE_FD;
    let wanted = BufferUse { size: SIZE, exports, ..BufferUse::storage() };
    let types = device.buffer_requirements(&wanted)?.memory_types;
    let readable = Properties::HOST_VISIBLE | Properties::HOST_COHERENT;
    let memory_type = card.facts().memory_types.first(types, readable).ok_or("no such memory")?;
    let prices = Memory::new(&device, MemorySpec { size: SIZE, memory_type, exports, mapped: true })?;

    // The same memory, in CUDA.
    let spec = ExternalSpec { fd: prices.export_opaque_fd()?, size: SIZE, dedicated: false };
    // SAFETY: the descriptor is Vulkan's, of `SIZE` bytes, from the same card; few descriptors
    // are open, and no other thread places any.
    let imported = unsafe { ExternalMemory::import_opaque_fd(&cuda, &context, spec) }?;
    let buffer = imported.mapped_buffer(&cuda, 0, SIZE)?;

    // CUDA writes one price; Vulkan's side reads it.
    let _current = context.current()?;
    let price = 61.25_f64;
    // SAFETY: the buffer is longer than the price, and `price` lives past the copy.
    unsafe { cuda.cuMemcpyHtoD_v2(buffer.ptr(), (&raw const price).cast(), 8) }.ok()?;
    // SAFETY: the context is current on this thread.
    unsafe { cuda.cuCtxSynchronize() }.ok()?;
    let at = prices.mapped().ok_or("not mapped")?.cast::<f64>();
    // SAFETY: the memory is mapped and aligned, and CUDA has finished writing it.
    println!("SPX 4500 call, read through Vulkan: {}", unsafe { at.read() });
    Ok(())
}
```

On an RTX A1000:

```text
SPX 4500 call, read through Vulkan: 61.25
```

## Who frees it

The owning types count each other. A registration holds its domain, a mapped buffer its import, an
import its context: whatever order you drop them in, the last holder frees. An exported descriptor
also keeps the memory itself alive, after the value that made it is gone.

One thing the types cannot see is across libraries: that the card still writes into a GPU buffer
whose Rust value you have dropped. So there is one rule to keep yourself: **keep the exporter's value
until the importer's is gone.**

## Who may write when

Sharing the bytes does not order the writes. In the example the processor waits for CUDA before it
reads. Between two devices, share a **timeline** as well: a counter both can raise and wait for.
Vulkan makes it (`Semaphore::<_, Timeline>`), CUDA imports it (`ExternalSemaphore`), and then

```text
 CUDA:    write the prices ─► signal 1                wait for 2 ─► write the next
 Vulkan:                      wait for 1 ─► draw ─► signal 2
```

Vulkan also wants to be told when a buffer leaves for another library and comes back:
`Queue::release` and `Queue::acquire` in [`devlib-vulkan`](https://github.com/serle/devlib/tree/main/crates/devlib-vulkan).

An RDMA card takes no part in a timeline: a program learns of its writes from a completion, or from
a word the peer writes last.

## Memory a device has for a while

The same question comes up inside one library. You give a drive a buffer to read into, and go on;
the drive writes it later. Until then the buffer must be neither read nor freed.

`devlib` makes that a **lease**. The submitting call takes the buffer by value, so your program no
longer has it, and gives it back with the completion. There are three ways to be told, after how the
library itself works:

| the owner's type says | your code runs | for example |
|---|---|---|
| `Inline<H>` | inside your own poll, as a handler | SPDK's `QueuePair` |
| `Polled` | you take finished work as values, after a poll | libibverbs' `Completions` |
| `Concurrent<H>` | on a thread of the library's | CUDA's `Stream` |

With CUDA, a quote is lent until the GPU reaches it:

```rust,no_run
use std::error::Error;
use std::sync::LazyLock;

use devlib::{Version, lease::SharedLeases};
use devlib_cuda::{Context, Stream, abi::CUresult};
use worldports_host::Host;

#[devlib::table(library = devlib_cuda::Cuda, requires("stream" = Version::number(12020)))]
struct Gpu {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceGetUuid_v2: _,
    cuDeviceGetAttribute: _,
    cuDevicePrimaryCtxRetain: _,
    cuDevicePrimaryCtxRelease_v2: _,
    cuCtxPushCurrent_v2: _,
    cuCtxPopCurrent_v2: _,
    cuStreamCreate: _,
    cuStreamDestroy_v2: _,
    cuStreamSynchronize: _,
    cuLaunchHostFunc: _,
}

struct Quote {
    strike: u32,
    price: f64,
}

/// Room for eight quotes lent at once. It lives as long as the process, since CUDA may still call
/// back after the stream is destroyed.
static LENT: LazyLock<SharedLeases<Quote, 8, CUresult>> = LazyLock::new(SharedLeases::new);
static RECORD: fn(Quote, CUresult) = record;

/// Runs on CUDA's thread, with the quote back.
fn record(quote: Quote, earlier: CUresult) {
    println!("SPX {} call: {} ({earlier})", quote.strike, quote.price);
}

fn main() -> Result<(), Box<dyn Error>> {
    let gpu = Gpu::resolve(&Host)?;
    let context = Context::primary(&gpu, 0)?;
    let _current = context.current()?;
    // SAFETY: a context is current on this thread.
    let mut stream = unsafe { Stream::new(&gpu, 0, &LENT, &RECORD) }?;
    // (the kernel that computes the price is queued here)
    // SAFETY: as above.
    unsafe { stream.host(&gpu, Quote { strike: 4500, price: 61.25 }) }
        .map_err(|refused| refused.to_string())?;
    // SAFETY: as above.
    unsafe { stream.synchronize(&gpu) }.ok()?;
    Ok(())
}
```

```text
SPX 4500 call: 61.25 (CUDA_SUCCESS)
```

A full table or a refused call hands the value back in its error. The rules, and what a lease costs,
are in the documentation of the module `devlib::lease`.

Next: [test without hardware](https://github.com/serle/devlib/blob/main/docs/guide/04-test-without-hardware.md).
