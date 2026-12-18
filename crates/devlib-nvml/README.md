# devlib-nvml

NVIDIA's management library, `libnvidia-ml.so.1`, for one question: how much more of a GPU's memory
can other devices reach?

One of the crates of [`devlib`](https://github.com/serle/devlib), which opens a device's library while
the program runs, so that one binary works on a machine with the device and on one without.

A network card reaches a GPU's memory through a window in the card's PCI address space, called BAR1.
Memory shared with the card takes room in it, and CUDA does not say how much is left.

```rust
use std::error::Error;

use devlib_nvml::{Bar1, Session};
use worldports_host::Host;

#[devlib::table(library = devlib_nvml::Nvml)]
struct Lib {
    nvmlInit_v2: _,
    nvmlShutdown: _,
    nvmlDeviceGetHandleByUUID: _,
    nvmlDeviceGetBAR1MemoryInfo: _,
}

fn window(uuid: [u8; 16]) -> Result<Bar1, Box<dyn Error>> {
    let lib = Lib::resolve(&Host)?;
    let session = Session::start(&lib)?;
    Ok(session.device(&lib, uuid)?.bar1(&lib)?)
}

fn main() {
    // a program over CUDA has it from `devlib_cuda::Context::uuid`
    let uuid = [0; 16];
    match window(uuid) {
        Ok(bar1) => println!("{} of {} MiB left to share", bar1.free >> 20, bar1.total >> 20),
        Err(why) => println!("{why}"),
    }
}
```

## What is in it

The four functions above, and two owners: `Session`, which stops the library when the last one goes,
and the `Device` it answers. The rest of NVML is not listed: a function it lacks goes in a table with
its signature, as [the guide
shows](https://github.com/serle/devlib/blob/main/docs/guide/01-load-a-driver.md#a-function-the-crate-does-not-list).

## What has run

Everything, on an RTX A1000 with driver 580.196.07; the size agreed with the one the kernel gives the
PCI window.

## Platform and licence

x86-64 Linux, kernel 7.0 or later; another target is a compile error. MIT or Apache-2.0, at your
option.
