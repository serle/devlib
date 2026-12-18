# devlib-spdk

SPDK 26.01, the library that drives an NVMe drive from your program and not from the kernel: its
functions, its C types, and Rust owners for controllers, queue pairs, buffers and block devices.

One of the crates of [`devlib`](https://github.com/serle/devlib), which opens a device's library while
the program runs, so that one binary works on a machine with the device and on one without.

The drive may be in this machine, or on another over RDMA or TCP: only the address changes.

```rust,no_run
use std::{error::Error, io};

use devlib_spdk::{Controller, ControllerSpec, Env, abi};
use worldports_host::Host;

#[devlib::table(library = devlib_spdk::Spdk)]
struct Storage {
    spdk_env_opts_init: _,
    spdk_env_init: _,
    spdk_env_fini: _,
    spdk_nvme_transport_id_parse: _,
    spdk_nvme_connect: _,
    spdk_nvme_detach: _,
    spdk_nvme_ctrlr_get_ns: _,
    spdk_nvme_ns_get_num_sectors: _,
    spdk_nvme_ns_get_sector_size: _,
}

fn main() -> Result<(), Box<dyn Error>> {
    let spdk = Storage::resolve(&Host)?;
    let mut opts = abi::spdk_env_opts::sized();
    // SAFETY: `opts` is zeros with its size set.
    unsafe { spdk.spdk_env_opts_init(&raw mut opts) };
    opts.name = c"reader".as_ptr();
    // SAFETY: `opts` is complete, and no other thread calls the library.
    let env = unsafe { Env::init(&spdk, &opts) }.map_err(io::Error::from)?;

    let at = c"trtype:TCP adrfam:IPv4 traddr:192.0.2.7 trsvcid:4420 subnqn:nqn.2016-06.io.spdk:cnode1";
    let mut trid = abi::spdk_nvme_transport_id::default();
    // SAFETY: `trid` is valid for the write, and `at` is a C string.
    if unsafe { spdk.spdk_nvme_transport_id_parse(&raw mut trid, at.as_ptr()) } != 0 {
        return Err("not an address".into());
    }
    let spec = ControllerSpec { trid: &trid, opts: None };
    // SAFETY: no options are given.
    let drive = unsafe { Controller::new(&spdk, &env, spec) }.map_err(io::Error::from)?;
    // SAFETY: the controller is attached.
    let ns = unsafe { spdk.spdk_nvme_ctrlr_get_ns(drive.as_ptr(), 1) };
    // SAFETY: `ns` is the controller's, which lives to the end.
    let blocks = unsafe { spdk.spdk_nvme_ns_get_num_sectors(ns) };
    // SAFETY: as above.
    let bytes = unsafe { spdk.spdk_nvme_ns_get_sector_size(ns) };
    println!("{blocks} blocks of {bytes} bytes");
    Ok(())
}
```

A read goes through a `QueuePair`, which keeps your buffer until the drive is done with it: the
crate's documentation has that program whole.

## What is in it

`Env`, `Controller`, `QueuePair` and `Dma` for the NVMe driver; `BdevDesc`, `IoChannel` and
`BlockQueue` for SPDK's block devices; `Cmb`, a drive's own memory; `MemoryDomain`, for memory the
drive's transport knows by another address. SPDK's libraries must be in the loader's cache or in
`LD_LIBRARY_PATH`.

## What has run

SPDK 26.01: an NVMe drive on the PCI bus, and SPDK's own target over RDMA and over TCP. SPDK has no
function that says its version, so its sonames stand for it.

## Platform and licence

x86-64 Linux, kernel 7.0 or later; another target is a compile error. MIT or Apache-2.0, at your
option. The C types are transcribed from SPDK's headers: see `NOTICE`.
