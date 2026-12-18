//! A port number is its environment's: two worlds, each with a DPDK of its own, each hold
//! port 0, and a second owner of it in one world is refused.
//!
//! A table of Rust functions stands for the library, so it needs no DPDK. `port.rs` has the
//! real one, which starts a single environment in a process.

use core::ffi::{CStr, c_char, c_int, c_uint, c_void};

use devlib::test_util::TableLoader;
use devlib_dpdk::codes::EBUSY;
use devlib_dpdk::{Bound, Eal, Port, PortSpec, abi};
use worldports::World;
use worldports_host::parts;

/// The calls a port with no queue makes.
#[devlib::table(library = devlib_dpdk::Dpdk)]
struct Ports {
    rte_eal_init: _,
    rte_eal_cleanup: _,
    rte_eal_iova_mode: _,
    rte_lcore_count: _,
    rte_eth_dev_info_get: _,
    rte_eth_dev_configure: _,
    rte_eth_rx_queue_setup: _,
    rte_eth_tx_queue_setup: _,
    rte_eth_dev_start: _,
    rte_eth_dev_stop: _,
    rte_eth_dev_close: _,
}

extern "C" fn version() -> *const c_char {
    c"DPDK 25.11.3".as_ptr()
}

extern "C" fn init(argc: c_int, _argv: *mut *mut c_char) -> c_int {
    argc - 1
}

extern "C" fn done() -> c_int {
    0
}

extern "C" fn iova_mode() -> abi::rte_iova_mode {
    abi::rte_iova_mode::VA
}

extern "C" fn one_lcore() -> c_uint {
    1
}

extern "C" fn info(_port: u16, _info: *mut abi::rte_eth_dev_info) -> c_int {
    0
}

extern "C" fn configure(_port: u16, _rx: u16, _tx: u16, _conf: *const abi::rte_eth_conf) -> c_int {
    0
}

extern "C" fn rx_setup(
    _port: u16,
    _queue: u16,
    _descriptors: u16,
    _node: c_uint,
    _conf: *const abi::rte_eth_rxconf,
    _pool: *mut abi::rte_mempool,
) -> c_int {
    0
}

extern "C" fn tx_setup(
    _port: u16,
    _queue: u16,
    _descriptors: u16,
    _node: c_uint,
    _conf: *const abi::rte_eth_txconf,
) -> c_int {
    0
}

extern "C" fn on_port(_port: u16) -> c_int {
    0
}

/// A world with a DPDK of its own, whose every call succeeds.
fn world() -> impl World {
    let eal: [(&CStr, *const c_void); 5] = [
        (c"rte_version", version as *const c_void),
        (c"rte_eal_init", init as *const c_void),
        (c"rte_eal_cleanup", done as *const c_void),
        (c"rte_eal_iova_mode", iova_mode as *const c_void),
        (c"rte_lcore_count", one_lcore as *const c_void),
    ];
    let ethdev: [(&CStr, *const c_void); 8] = [
        (c"rte_eth_dev_count_avail", done as *const c_void),
        (c"rte_eth_dev_info_get", info as *const c_void),
        (c"rte_eth_dev_configure", configure as *const c_void),
        (c"rte_eth_rx_queue_setup", rx_setup as *const c_void),
        (c"rte_eth_tx_queue_setup", tx_setup as *const c_void),
        (c"rte_eth_dev_start", on_port as *const c_void),
        (c"rte_eth_dev_stop", on_port as *const c_void),
        (c"rte_eth_dev_close", on_port as *const c_void),
    ];
    // Each only says its file is there: neither is called.
    let mempool: [(&CStr, *const c_void); 1] = [(c"rte_mempool_free", done as *const c_void)];
    let mbuf: [(&CStr, *const c_void); 1] = [(c"rte_pktmbuf_pool_create", done as *const c_void)];
    let loader = TableLoader::new();
    // SAFETY: (the four) each function that is called has the signature the catalogue gives its
    // name, and a Rust function lives for the process.
    let loader = unsafe { loader.library(c"librte_eal.so.26", &eal) };
    // SAFETY: as above.
    let loader = unsafe { loader.library(c"librte_ethdev.so.26", &ethdev) };
    // SAFETY: as above.
    let loader = unsafe { loader.library(c"librte_mempool.so.26", &mempool) };
    // SAFETY: as above.
    let loader = unsafe { loader.library(c"librte_mbuf.so.26", &mbuf) };
    parts! { loader: loader }
}

/// Port 0 started with no queue, or the errno it was refused with.
fn port_0<W: World>(d: &Bound<W, &'static Ports>, eal: &Eal<W>) -> Result<Port<W>, Option<i32>> {
    let conf = abi::rte_eth_conf::default();
    let spec = PortSpec {
        id: 0,
        conf: &conf,
        rx: &[],
        tx: &[],
    };
    // SAFETY: the EAL is this world's, nothing else touches the port, and the conf holds no
    // pointer.
    unsafe { Port::start(d, eal, spec) }.map_err(|e| e.error().raw_os_error())
}

#[test]
fn each_world_has_its_own_port_0() {
    let (here, there) = (world(), world());
    let d = Ports::resolve(&here).expect("the first world's library");
    let other = Ports::resolve(&there).expect("the second world's");
    // SAFETY: (both) the stand-in writes to no descriptor.
    let eal = unsafe { Eal::init(&d, &[]) }.expect("started");
    // SAFETY: as above.
    let other_eal = unsafe { Eal::init(&other, &[]) }.expect("the other world's own");

    let first = port_0(&d, &eal).expect("port 0");
    let second = port_0(&other, &other_eal).expect("the other world's port 0");
    let busy = Some(EBUSY.get());
    assert_eq!(port_0(&d, &eal).map(drop), Err(busy), "one owner a world");
    assert_eq!(port_0(&other, &other_eal).map(drop), Err(busy));

    // Closing one world's port frees its number there, and only there.
    first.close().expect("the last count");
    assert_eq!(port_0(&other, &other_eal).map(drop), Err(busy));
    drop(port_0(&d, &eal).expect("free again"));
    drop(port_0(&d, &eal).expect("a drop gives it back too"));
    drop(second);
}
