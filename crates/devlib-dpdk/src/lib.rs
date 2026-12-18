//! DPDK, the Data Plane Development Kit, for devlib: the library and its release ([`Dpdk`]), its
//! entries as world calls (one type and one method per C function, on [`Bound`]), the three
//! functions its headers compile into each program, written again in Rust ([`rx_burst`],
//! [`tx_burst`], [`alloc_bulk`]), its C types ([`abi`]), and its owners: the environment,
//! started once and counted ([`Eal`]), a pool of packets ([`Mempool`]) and a started port
//! ([`Port`]), each counted and holding counts of what it hangs from, and a burst's packets
//! ([`Packets`]).
//!
//! A consumer declares the entries it needs as a table, and calls them as methods of what
//! `resolve` answers. A port's and a queue's calls answer 0 or a negated errno; the
//! environment's, a pool's and memory's answer -1 or null and leave the reason in `rte_errno`,
//! which [`errno`] reads.
//!
//! ```no_run
//! use devlib_dpdk::{Eal, Mempool, MempoolSpec, Packets, abi};
//! use worldports::World;
//!
//! #[devlib::table(library = devlib_dpdk::Dpdk)]
//! struct Feed {
//!     rte_eal_init: _,
//!     rte_eal_cleanup: _,
//!     rte_eal_iova_mode: _,
//!     rte_lcore_count: _,
//!     rte_eth_dev_configure: _,
//!     rte_eth_rx_queue_setup: _,
//!     rte_eth_dev_start: _,
//!     rte_pktmbuf_pool_create: _,
//!     rte_mempool_free: _,
//!     rte_mempool_in_use_count: _,
//!     rte_pktmbuf_free_bulk: _,
//!     // what `rx_burst` is made of
//!     rte_eth_fp_ops: _,
//!     rte_eth_call_rx_callbacks: _,
//! }
//!
//! /// Receives on queue 0 of port 0 until `each` says to stop.
//! ///
//! /// # Safety
//! ///
//! /// Standard input is `/dev/null`; port 0 exists and nothing else uses it.
//! unsafe fn receive<W: World>(
//!     w: &W,
//!     mut each: impl FnMut(&[u8]) -> bool,
//! ) -> Result<(), Box<dyn std::error::Error>> {
//!     let feed = Feed::resolve(w)?;
//!     // SAFETY: the caller's contract.
//!     let eal = unsafe { Eal::init(&feed, &["--in-memory", "--lcores", "0@0"]) }
//!         .map_err(|e| e.into_parts().1)?;
//!     let spec = MempoolSpec {
//!         name: c"quotes",
//!         packets: 8191,
//!         cache: 256,
//!         private: 0,
//!         room: 2176,
//!         node: None,
//!     };
//!     let pool = Mempool::new(&feed, &eal, spec).map_err(|e| e.into_parts().1)?;
//!     let conf = abi::rte_eth_conf::default();
//!     // SAFETY: the port exists and is stopped; `conf` outlives the call.
//!     let mut code = unsafe { feed.rte_eth_dev_configure(0, 1, 0, &raw const conf) };
//!     if code == 0 {
//!         // SAFETY: the port is configured, and the pool outlives it.
//!         code = unsafe {
//!             feed.rte_eth_rx_queue_setup(0, 0, 1024, 0, core::ptr::null(), pool.as_ptr())
//!         };
//!     }
//!     if code == 0 {
//!         // SAFETY: the queue is set up.
//!         code = unsafe { feed.rte_eth_dev_start(0) };
//!     }
//!     if code != 0 {
//!         // these answer a negated errno
//!         return Err(std::io::Error::from_raw_os_error(-code).into());
//!     }
//!     let mut quotes = Packets::<_, 32>::new(&feed);
//!     loop {
//!         // SAFETY: port 0 is started, queue 0 was set up, only this thread uses it, and
//!         // no thread stops the port meanwhile.
//!         unsafe { quotes.receive(&feed, 0, 0) };
//!         for &packet in quotes.as_slice() {
//!             // SAFETY: the port handed the packet over, with its own pointers filled in.
//!             if !each(unsafe { (*packet).data() }) {
//!                 return Ok(());
//!             }
//!         }
//!         quotes.clear(); // one call gives all of them back
//!     }
//! }
//! ```
//!
//! `resolve` never waits: while another thread of the same world binds the library or resolves
//! the same table, it answers [`LoadError::NotYet`](devlib::LoadError::NotYet), which says to
//! ask again and is no refusal. `resolve_by` waits, until a deadline on the world's clock.
//!
//! # What does not compile
//!
//! A burst needs every entry it is made of: `tx_burst` on a table without
//! `rte_eth_call_tx_callbacks` names the missing entry.
//!
//! ```compile_fail,E0277
//! #[devlib::table(library = devlib_dpdk::Dpdk)]
//! struct Sender {
//!     rte_eth_fp_ops: _,
//! }
//!
//! unsafe fn send<W: worldports::World>(w: &W, pkts: &mut [*mut devlib_dpdk::abi::rte_mbuf]) {
//!     let sender = Sender::resolve(w).unwrap();
//!     unsafe { sender.tx_burst(0, 0, pkts) };
//! }
//! ```
//!
//! A thread's word is that thread's: its handle does not move to another.
//!
//! ```compile_fail,E0277
//! fn elsewhere<W: worldports::World + Sync>(w: &W) {
//!     let lcore = devlib_dpdk::per_lcore__lcore_id::resolve(w).unwrap();
//!     std::thread::scope(|s| {
//!         s.spawn(move || lcore.read());
//!     });
//! }
//! ```
//!
//! An entry DPDK may remove in any release is held as `Option<_>`, never bare.
//!
//! ```compile_fail
//! #[devlib::table(library = devlib_dpdk::Dpdk)]
//! struct Clock {
//!     rte_eth_read_clock: _,
//! }
//! ```
//!
//! A burst is from 1 to 65,535 packets.
//!
//! ```compile_fail,E0080
//! #[devlib::table(library = devlib_dpdk::Dpdk)]
//! struct Free {
//!     rte_pktmbuf_free_bulk: _,
//! }
//!
//! let free = Free::resolve(&worldports_host::Host).unwrap();
//! let _ = devlib_dpdk::Packets::<_, 0>::new(&free);
//! ```
//!
//! Each of these compiles once put right:
//!
//! ```no_run
//! #[devlib::table(library = devlib_dpdk::Dpdk)]
//! struct Sender {
//!     rte_eth_fp_ops: _,
//!     rte_eth_call_tx_callbacks: _,
//!     rte_pktmbuf_free_bulk: _,
//!     rte_eth_read_clock: Option<_>,
//! }
//!
//! unsafe fn send<W: worldports::World>(w: &W, pkts: &mut [*mut devlib_dpdk::abi::rte_mbuf]) {
//!     let sender = Sender::resolve(w).unwrap();
//!     // SAFETY: the caller's contract is `tx_burst`'s.
//!     unsafe { sender.tx_burst(0, 0, pkts) };
//!     let lcore = devlib_dpdk::per_lcore__lcore_id::resolve(w).unwrap();
//!     let _ = lcore.read();
//!     let _ = devlib_dpdk::Packets::<_, 1>::new(&sender);
//! }
//!
//! let sender = Sender::resolve(&worldports_host::Host).unwrap();
//! let _ = devlib_dpdk::Packets::<_, 1>::new(&sender);
//! ```
//!
//! Everything here is `unsafe` to call, as the C functions are. Beyond each function's own
//! contract, four conditions recur: the EAL was started by this process, in this world; a port
//! and a queue number came from DPDK, and the queue was set up, which nothing checks on the fast
//! path; no thread starts, stops, configures or closes a port while a burst on it runs; and one
//! thread at a time uses a queue.
//!
//! # Platform
//!
//! x86-64 Linux only: the types of [`abi`] are laid out as DPDK 25.11's headers lays them out
//! there, which the crate's tests check against the installed headers. Building for another
//! target is a compile error, until its layouts are checked the same way.

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!(
    "devlib-dpdk speaks DPDK's ABI as x86-64 Linux lays it out: another target needs its own layouts checked first"
);

pub mod abi;
mod catalogue;
pub mod codes;
mod eal;
mod error;
mod external;
mod inline;
mod iova;
mod library;
mod mempool;
mod packets;
mod port;
mod split;

pub use catalogue::{
    Always, Bound, Labelled, alloc_bulk, per_lcore__lcore_id, per_lcore__rte_errno,
    rte_dev_dma_map, rte_dev_dma_unmap, rte_eal_cleanup, rte_eal_init, rte_eal_iova_mode,
    rte_eal_process_type, rte_eal_remote_launch, rte_eal_wait_lcore, rte_epoll_wait,
    rte_eth_add_rx_callback, rte_eth_add_tx_callback, rte_eth_allmulticast_disable,
    rte_eth_allmulticast_enable, rte_eth_call_rx_callbacks, rte_eth_call_tx_callbacks,
    rte_eth_dev_close, rte_eth_dev_configure, rte_eth_dev_count_avail,
    rte_eth_dev_default_mac_addr_set, rte_eth_dev_get_port_by_name, rte_eth_dev_info_get,
    rte_eth_dev_rss_hash_conf_get, rte_eth_dev_rss_hash_update, rte_eth_dev_rss_reta_query,
    rte_eth_dev_rss_reta_update, rte_eth_dev_rx_intr_ctl_q, rte_eth_dev_rx_intr_ctl_q_get_fd,
    rte_eth_dev_rx_intr_disable, rte_eth_dev_rx_intr_enable, rte_eth_dev_rx_queue_start,
    rte_eth_dev_rx_queue_stop, rte_eth_dev_set_mc_addr_list, rte_eth_dev_set_mtu,
    rte_eth_dev_socket_id, rte_eth_dev_start, rte_eth_dev_stop, rte_eth_fp_ops,
    rte_eth_link_get_nowait, rte_eth_macaddr_get, rte_eth_promiscuous_disable,
    rte_eth_promiscuous_enable, rte_eth_read_clock, rte_eth_remove_rx_callback,
    rte_eth_remove_tx_callback, rte_eth_rx_queue_setup, rte_eth_stats_get,
    rte_eth_timesync_adjust_freq, rte_eth_timesync_adjust_time, rte_eth_timesync_disable,
    rte_eth_timesync_enable, rte_eth_timesync_read_rx_timestamp, rte_eth_timesync_read_time,
    rte_eth_timesync_read_tx_timestamp, rte_eth_timesync_write_time, rte_eth_tx_done_cleanup,
    rte_eth_tx_queue_setup, rte_extmem_attach, rte_extmem_detach, rte_extmem_register,
    rte_extmem_unregister, rte_flow_create, rte_flow_destroy, rte_flow_flush, rte_flow_validate,
    rte_lcore_count, rte_mbuf_dyn_rx_timestamp_register, rte_mbuf_dynfield_lookup,
    rte_mbuf_dynfield_register, rte_mbuf_dynfield_register_offset, rte_mbuf_dynflag_lookup,
    rte_mbuf_dynflag_register, rte_mem_virt2iova, rte_mem_virt2phy, rte_mempool_avail_count,
    rte_mempool_free, rte_mempool_in_use_count, rte_mempool_mem_iter, rte_mempool_ops_table,
    rte_pktmbuf_free_bulk, rte_pktmbuf_pool_create, rte_pktmbuf_pool_create_extbuf,
    rte_thread_register, rte_thread_unregister, rx_burst, tx_burst,
};
pub use codes::errno;
pub use eal::{Eal, IovaShare};
pub use error::{CloseError, CreateError, DestroyError, NotEnded};
pub use external::{DmaMap, External, ExternalPoolSpec, MapError};
pub use iova::{Overlaps, ShareError, Unmapper};
pub use library::{Dpdk, status};
pub use mempool::{Chunk, Mempool, MempoolSpec};
pub use packets::Packets;
pub use port::{Port, PortFacts, PortSpec, RxQueue, TxQueue};
pub use split::{Split, SplitNotOffered};
