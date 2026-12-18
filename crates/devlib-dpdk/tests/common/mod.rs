//! What the tests on the real library share beside the core's test kit: a table of every
//! entry, and the one start of the EAL a process gets.
//!
//! Every test here uses software ports only (`net_null`, `net_ring`), with no huge pages and
//! no bus scan: nothing touches a card.

use core::ffi::CStr;
use std::io;

use devlib::LoadError;
use devlib::test_util::absent;
use devlib_dpdk::Eal;
use worldports::World;

/// Every function and global of the family.
#[devlib::table(library = devlib_dpdk::Dpdk)]
pub struct All {
    rte_eth_fp_ops: _,
    rte_mempool_ops_table: _,
    rte_eal_init: _,
    rte_eal_cleanup: _,
    rte_eal_process_type: _,
    rte_eal_iova_mode: _,
    rte_lcore_count: _,
    rte_eal_remote_launch: _,
    rte_eal_wait_lcore: _,
    rte_thread_register: _,
    rte_thread_unregister: _,
    rte_epoll_wait: _,
    rte_extmem_register: _,
    rte_extmem_unregister: _,
    rte_extmem_attach: _,
    rte_extmem_detach: _,
    rte_dev_dma_map: _,
    rte_dev_dma_unmap: _,
    rte_mem_virt2phy: _,
    rte_mem_virt2iova: _,
    rte_pktmbuf_pool_create: _,
    rte_pktmbuf_pool_create_extbuf: _,
    rte_mempool_free: _,
    rte_mempool_avail_count: _,
    rte_mempool_in_use_count: _,
    rte_mempool_mem_iter: _,
    rte_pktmbuf_free_bulk: _,
    rte_mbuf_dynfield_register: _,
    rte_mbuf_dynfield_register_offset: _,
    rte_mbuf_dynfield_lookup: _,
    rte_mbuf_dynflag_register: _,
    rte_mbuf_dynflag_lookup: _,
    rte_mbuf_dyn_rx_timestamp_register: _,
    rte_eth_dev_count_avail: _,
    rte_eth_dev_get_port_by_name: _,
    rte_eth_dev_info_get: _,
    rte_eth_dev_configure: _,
    rte_eth_rx_queue_setup: _,
    rte_eth_tx_queue_setup: _,
    rte_eth_dev_start: _,
    rte_eth_dev_stop: _,
    rte_eth_dev_rx_queue_stop: _,
    rte_eth_dev_rx_queue_start: _,
    rte_eth_dev_close: _,
    rte_eth_dev_socket_id: _,
    rte_eth_macaddr_get: _,
    rte_eth_dev_default_mac_addr_set: _,
    rte_eth_dev_set_mc_addr_list: _,
    rte_eth_dev_set_mtu: _,
    rte_eth_promiscuous_enable: _,
    rte_eth_promiscuous_disable: _,
    rte_eth_allmulticast_enable: _,
    rte_eth_allmulticast_disable: _,
    rte_eth_link_get_nowait: _,
    rte_eth_stats_get: _,
    rte_eth_dev_rss_hash_update: _,
    rte_eth_dev_rss_hash_conf_get: _,
    rte_eth_dev_rss_reta_update: _,
    rte_eth_dev_rss_reta_query: _,
    rte_eth_call_rx_callbacks: _,
    rte_eth_call_tx_callbacks: _,
    rte_eth_add_rx_callback: _,
    rte_eth_add_tx_callback: _,
    rte_eth_remove_rx_callback: _,
    rte_eth_remove_tx_callback: _,
    rte_eth_tx_done_cleanup: _,
    rte_eth_dev_rx_intr_enable: _,
    rte_eth_dev_rx_intr_disable: _,
    rte_eth_dev_rx_intr_ctl_q: _,
    rte_eth_dev_rx_intr_ctl_q_get_fd: _,
    rte_eth_read_clock: Option<_>,
    rte_eth_timesync_enable: _,
    rte_eth_timesync_disable: _,
    rte_eth_timesync_read_time: _,
    rte_eth_timesync_write_time: _,
    rte_eth_timesync_adjust_time: _,
    rte_eth_timesync_adjust_freq: Option<_>,
    rte_eth_timesync_read_rx_timestamp: _,
    rte_eth_timesync_read_tx_timestamp: _,
    rte_flow_validate: _,
    rte_flow_create: _,
    rte_flow_destroy: _,
    rte_flow_flush: _,
}

/// The family's calls in a world.
pub type Bound<W> = devlib_dpdk::Bound<W, &'static All>;

/// The table in `w`; `None`, said once, where this machine has no DPDK of ABI 26.
pub fn dpdk<W: World>(w: &W) -> Option<Bound<W>> {
    match All::resolve(w) {
        Ok(dp) => Some(dp),
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            absent("DPDK's libraries of ABI 26 are not installed");
            None
        }
        Err(other) => panic!("DPDK is installed and did not resolve: {other}"),
    }
}

/// Points standard input at `/dev/null`: the EAL writes to descriptor 0 when work is launched
/// on a core that is not enabled, and a test owns no terminal.
pub fn no_standard_input() {
    // SAFETY: a C string, and flags `open` knows.
    let null = unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_RDWR) };
    assert!(null >= 0, "/dev/null opens");
    // SAFETY: both descriptors are this process's own.
    assert_eq!(unsafe { libc::dup2(null, 0) }, 0);
    // SAFETY: the descriptor is this function's own, and not used again.
    unsafe { libc::close(null) };
}

/// The EAL's options for a test: no huge pages, no bus scan, nothing shared with another
/// process, two lcores on whatever CPUs the machine has, and the software ports asked for.
pub fn eal_options(vdevs: &[&str]) -> Vec<String> {
    let cpus = std::thread::available_parallelism().map_or(1, usize::from);
    let lcores = format!("(0,1)@(0-{})", cpus - 1);
    let mut args = vec![
        "--no-huge".to_owned(),
        "--no-pci".to_owned(),
        "--in-memory".to_owned(),
        "--no-telemetry".to_owned(),
        "-m".to_owned(),
        "64".to_owned(),
        "--lcores".to_owned(),
        lcores,
        "--log-level".to_owned(),
        "critical".to_owned(),
    ];
    for vdev in vdevs {
        args.push("--vdev".to_owned());
        args.push((*vdev).to_owned());
    }
    args
}

/// Starts the EAL with [`eal_options`], standard input at `/dev/null` first.
pub fn start_eal<W: World>(d: &Bound<W>, vdevs: &[&str]) -> Result<Eal<W>, io::Error> {
    no_standard_input();
    let options = eal_options(vdevs);
    let args: Vec<&str> = options.iter().map(String::as_str).collect();
    // SAFETY: standard input is `/dev/null`.
    unsafe { Eal::init(d, &args) }.map_err(|e| e.into_parts().1)
}
/// A port's number, by the name its `--vdev` argument gave it.
pub fn port<W: World>(d: &Bound<W>, name: &CStr) -> u16 {
    let mut port = u16::MAX;
    // SAFETY: the EAL is started, the name is a C string and `port` is valid for the write.
    let code = unsafe { d.rte_eth_dev_get_port_by_name(name.as_ptr(), &raw mut port) };
    assert_eq!(code, 0, "{name:?} is a port");
    port
}

/// Configures `port` with one queue each way over `pool`, and starts it.
pub fn bring_up<W: World>(d: &Bound<W>, port: u16, pool: *mut devlib_dpdk::abi::rte_mempool) {
    let conf = devlib_dpdk::abi::rte_eth_conf::default();
    assert_eq!(
        // SAFETY: the port exists and is stopped; `conf` outlives the call.
        unsafe { d.rte_eth_dev_configure(port, 1, 1, &raw const conf) },
        0
    );
    assert_eq!(
        // SAFETY: the port is configured, and the pool outlives it.
        unsafe { d.rte_eth_rx_queue_setup(port, 0, 64, 0, core::ptr::null(), pool) },
        0
    );
    assert_eq!(
        // SAFETY: the port is configured.
        unsafe { d.rte_eth_tx_queue_setup(port, 0, 64, 0, core::ptr::null()) },
        0
    );
    // SAFETY: both queues are set up.
    assert_eq!(unsafe { d.rte_eth_dev_start(port) }, 0);
}

/// Stops and closes `port`; its queues' packets go back to their pool.
pub fn take_down<W: World>(d: &Bound<W>, port: u16) {
    // SAFETY: no burst runs on the port.
    assert_eq!(unsafe { d.always().rte_eth_dev_stop(port) }, 0);
    // SAFETY: the port is stopped, and its number is not used again.
    assert_eq!(unsafe { d.always().rte_eth_dev_close(port) }, 0);
}
