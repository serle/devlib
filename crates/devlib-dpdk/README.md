# devlib-dpdk

DPDK 25.11, the library that drives a network card from your program and not from the kernel: its
functions, its C types, and Rust owners for its environment, packet pools, ports and bursts.

One of the crates of [`devlib`](https://github.com/serle/devlib), which opens a device's library while
the program runs, so that one binary works on a machine with the device and on one without.

This receives a burst on `net_null`, a port DPDK makes in software, so it needs no card:

```rust,no_run
use std::{error::Error, io};

use devlib_dpdk::{Eal, Mempool, MempoolSpec, Packets, Port, PortSpec, RxQueue, abi};
use worldports_host::Host;

#[devlib::table(library = devlib_dpdk::Dpdk)]
struct Feed {
    rte_eal_init: _,
    rte_eal_cleanup: _,
    rte_eal_iova_mode: _,
    rte_lcore_count: _,
    rte_pktmbuf_pool_create: _,
    rte_mempool_free: _,
    rte_mempool_in_use_count: _,
    rte_eth_dev_configure: _,
    rte_eth_dev_info_get: _,
    rte_eth_rx_queue_setup: _,
    rte_eth_tx_queue_setup: _,
    rte_eth_dev_start: _,
    rte_eth_dev_stop: _,
    rte_eth_dev_close: _,
    rte_eth_fp_ops: _,
    rte_eth_call_rx_callbacks: _,
    rte_pktmbuf_free_bulk: _,
}

fn main() -> Result<(), Box<dyn Error>> {
    let feed = Feed::resolve(&Host)?;
    let args = ["--no-huge", "--no-pci", "--in-memory", "--lcores", "0@0", "--vdev", "net_null0"];
    // SAFETY: the process starts DPDK once, here, and its standard input is `/dev/null`.
    let eal = unsafe { Eal::init(&feed, &args) }.map_err(io::Error::from)?;
    let spec = MempoolSpec {
        name: c"quotes",
        packets: 1023,
        cache: 0,
        private: 0,
        room: 2176,
        node: None,
    };
    let pool = Mempool::new(&feed, &eal, spec).map_err(io::Error::from)?;
    let rx = [RxQueue { descriptors: 64, node: None, conf: None, pool: &pool, split: None }];
    let spec = PortSpec { id: 0, conf: &abi::rte_eth_conf::default(), rx: &rx, tx: &[] };
    // SAFETY: port 0 is the one named above, and nothing else uses it.
    let port = unsafe { Port::start(&feed, &eal, spec) }.map_err(io::Error::from)?;

    let mut burst = Packets::<_, 32>::new(&feed);
    // SAFETY: the port is started, has queue 0, and only this thread uses it.
    unsafe { burst.receive(&feed, port.id(), 0) };
    println!("{} packets", burst.as_slice().len());
    burst.clear(); // back to the pool, in one call
    Ok(())
}
```

```text
32 packets
```

(DPDK's own log comes before it, on standard error.)

DPDK wants every library of its release to agree, so this crate takes ABI 26 and no other. Its fast
functions are not in the library at all: the headers compile them into each program, so they are
written again here (`rx_burst`, `tx_burst`, `alloc_bulk`).

## What is in it

`Eal`, `Mempool`, `Port` and `Packets`, as above; `External` and `DmaMap`, for packets in memory of
your own; a receive split over two pools, headers apart from bodies, where the card offers it.

## What has run

DPDK 25.11.3, on its software ports and on a cabled port of a real card. Receiving into a GPU's
memory is not offered: DPDK 25.11's ConnectX driver does not take it as a dma-buf.

## Platform and licence

x86-64 Linux, kernel 7.0 or later; another target is a compile error. MIT or Apache-2.0, at your
option. The C types are transcribed from DPDK's headers: see `NOTICE`.
