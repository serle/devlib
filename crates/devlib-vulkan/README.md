# devlib-vulkan

Vulkan, through its loader `libvulkan.so.1`: 60 commands, their C types, and Rust owners for what
sharing memory needs (devices, memory, images and semaphores that export and import).

One of the crates of [`devlib`](https://github.com/serle/devlib), which opens a device's library while
the program runs, so that one binary works on a machine with the device and on one without.

Recording and submitting work has no owners: you do it through a table of the commands, read from a
device.

```rust,no_run
use std::error::Error;

use devlib_vulkan::{
    BufferUse, Device, DeviceSpec, Exports, Extensions, Instance, InstanceSpec, Memory, MemorySpec,
    PhysicalDevice, Properties, QueueAsk, Refusal, Select, Semaphore, Timeline,
    TimelineSpec,
};
use worldports_host::Host;

#[devlib::table(library = devlib_vulkan::Vulkan)]
struct Setup {
    vkCreateInstance: _,
}

fn main() -> Result<(), Box<dyn Error>> {
    let setup = Setup::resolve(&Host)?;
    let instance = Instance::new(&setup, InstanceSpec::default())?;
    let card = PhysicalDevice::select(&instance, Select::Index(0))?;
    let spec = DeviceSpec {
        queues: &[QueueAsk { family: 0, count: 1 }],
        extensions: Extensions {
            memory_fd: true,
            dma_buf: true,
            semaphore_fd: true,
            ..Extensions::default()
        },
        ..DeviceSpec::default()
    };
    let device = Device::new(&card, spec).map_err(Refusal::from)?;

    // 2 MiB this program can write, which leaves as a dma-buf.
    let (size, exports) = (2 << 20, Exports::DMA_BUF);
    let wanted = BufferUse { size, exports, ..BufferUse::storage() };
    let types = device.buffer_requirements(&wanted)?.memory_types;
    let writable = Properties::HOST_VISIBLE | Properties::HOST_COHERENT;
    let memory_type = card.facts().memory_types.first(types, writable).ok_or("no such memory")?;
    let prices = Memory::new(&device, MemorySpec { size, memory_type, exports, mapped: true })?;
    let shared = prices.export_dma_buf()?;

    // The counter the work raises, which another library on this GPU can wait for.
    let spec = TimelineSpec { initial: 0, exportable: true };
    let done = Semaphore::<_, Timeline>::new(&device, spec)?;
    let _handle = done.export_opaque_fd()?;

    println!("{}: {} bytes to share", card.facts().name, shared.size());
    Ok(())
}
```

```text
NVIDIA RTX A1000: 2097152 bytes to share
```

Every owner is counted and holds its parent: memory and semaphores hold their device, the
device its instance. The last count to drop destroys; `destroy`/`free` end it now and give
the owner back while a clone holds a count. A forked child is refused (`Forked`) before any
call through an owner its parent made.

## What it holds

- `abi`: the C types of the 60 rows, laid out as `<vulkan/vulkan_core.h>` lays them out
  (checked against the header by `tests/abi.rs`), and `VkResult` with its 48 codes.
- The catalogue: 15 commands found by name and 45 read through `vkGetDeviceProcAddr` for one
  device (`per_handle(handle = abi::VkDevice)`); `Device::table` reads a table of them for a
  device. Every failure code a test may ask for is the registry's (`tests/registry.rs`).
- `Instance`, `PhysicalDevice` and its `Facts` (UUIDs, memory types and heaps, queue families,
  what semaphores export, the extensions offered), `Device` and `Queue`.
- `Memory`: allocated with the exports it may give and mapped if asked; exported as an opaque
  descriptor or a dma-buf; imported from either, or from host pages (as a cached type).
- `Image`: a two-dimensional image made with a list of DRM format modifiers (the numbers that
  name how texels are arranged), of which the driver picks one; bound to memory of its own,
  which exports as any `Memory` does. `modifier()` and `planes()` are what the other side
  needs. `PhysicalDevice::format_modifiers` lists what a device has for a format, and
  `Device::image_modifiers` which of a list suit an image and its exports.
- `Semaphore<Timeline>` (read, waited for by a deadline, signalled, shared) and
  `Semaphore<Binary>` (sync files where offered).
- `Queue::release` and `Queue::acquire`: the `VkBufferMemoryBarrier2` that hands a
  `BufferRange` to `Outside::External` or `Outside::Foreign`, and takes it back.
- Errors: `CreateError` and `ImportError` give back what they were handed (a spec, a
  descriptor), `DestroyError` the owner, `CallError` names the entry; each holds a `Refusal`.

A failed import gives its descriptor back open. The crate keeps a duplicate before handing
the number to the driver, and after a failure closes the number only if it still names the
same file (`kcmp`), since a driver may or may not have closed it.

## What is checked, and where

On x86-64 Linux, the loader 1.4.341, an NVIDIA RTX A1000 (driver API 1.4.312) and llvmpipe
(Mesa, API 1.4.354): every test runs on both, and says so and passes where the loader or a
device is absent. Behind `test_hw`, work runs on the GPUs: a fill and a copy read by the host
after the timeline; the `EXTERNAL` pair (two devices on the A1000 sharing memory and a
timeline by opaque descriptor); the `FOREIGN` pair (the A1000 hands a dma-buf and a sync file
to llvmpipe); texels copied into a tiled image and back; the GPU writing imported memfd pages; and a sync file polled through the world.

## What is not yet built

- Owners of buffers, command pools, command buffers and fences: their rows are catalogued, and
  a consumer records and submits through `Device::table`, as the `test_hw` lanes do.
- Image views, samplers, an imported image, and the barrier that hands an image to another
  API: a consumer writes the `VkImageMemoryBarrier2` itself.

## Platform

x86-64 Linux, kernel 7.0 or later. Building for another target is a compile error.

## Notice

The C types and constants are transcribed from the Khronos registry and headers, under
Apache-2.0 OR MIT; see `NOTICE` and `LICENSES/`. The crate is licensed as the workspace is:
MIT or Apache-2.0, at your option.
