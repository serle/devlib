# devlib-cuda

NVIDIA's CUDA driver, `libcuda.so.1`: its functions, its C types, and Rust owners for contexts,
memory, events and streams.

One of the crates of [`devlib`](https://github.com/serle/devlib), which opens a device's library while
the program runs, so that one binary works on a machine with the device and on one without.

```rust
use devlib::Version;
use devlib_cuda::abi::CUdevice;
use worldports_host::Host;

#[devlib::table(library = devlib_cuda::Cuda, requires("memory" = Version::number(12020)))]
struct Gpu {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceTotalMem_v2: _,
}

fn main() {
    let gpu = match Gpu::resolve(&Host) {
        Ok(gpu) => gpu,
        Err(why) => return println!("{why}"),
    };
    let (mut device, mut bytes) = (CUdevice(0), 0);
    // SAFETY: `cuInit` takes 0.
    let read = unsafe { gpu.cuInit(0) }.ok()
        // SAFETY: `device` is valid for the write.
        .and_then(|()| unsafe { gpu.cuDeviceGet(&raw mut device, 0) }.ok())
        // SAFETY: `bytes` is valid for the write, and the driver answered `device`.
        .and_then(|()| unsafe { gpu.cuDeviceTotalMem_v2(&raw mut bytes, device) }.ok());
    match read {
        Ok(()) => println!("{} MiB on the GPU", bytes >> 20),
        Err(code) => println!("no GPU: {code}"),
    }
}
```

## What is in it

- A table's functions are methods of what `resolve` answers, with CUDA's own names. They are unsafe,
  as in C. The crate's documentation lists them, and `abi` has their types.
- `Context`: a GPU's primary context, made current on a thread by a guard.
- `VmmAllocation`: memory on the GPU that leaves as a dma-buf, for a network card, or as an opaque
  descriptor, for another process.
- `ExternalMemory`, `ExternalSemaphore`: Vulkan's memory and semaphores, used from CUDA.
- `Stream`: functions of your own, run when the GPU reaches them, each with a value lent to it.
- `Event`, `write_word`, `wait_word`: what a stream has reached.

A function missing from the list goes in a table with its signature: [a function the crate does not
list](https://github.com/serle/devlib/blob/main/docs/guide/01-load-a-driver.md#a-function-the-crate-does-not-list).

## What has run

Everything above, on an RTX A1000 with driver 580.196.07 (CUDA 13.0). No other card or driver has
been tried. A dma-buf needs NVIDIA's open kernel module.

## Platform and licence

x86-64 Linux, kernel 7.0 or later; another target is a compile error. MIT or Apache-2.0, at your
option.
