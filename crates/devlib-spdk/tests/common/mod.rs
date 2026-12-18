//! What the tests on the real library share beside the core's test kit: a table of every
//! entry, and the one start of the env layer a process gets.
//!
//! Every test here runs without huge pages and without the PCI bus: nothing touches a drive.

pub mod range;
pub mod stage;
pub mod target;

use core::ffi::CStr;

use devlib::LoadError;
use devlib::test_util::absent;
use devlib_spdk::{Env, abi};
use worldports::World;

/// Every function of the family.
#[devlib::table(library = devlib_spdk::Spdk)]
pub struct All {
    spdk_env_opts_init: _,
    spdk_env_init: _,
    spdk_env_fini: _,
    spdk_env_dpdk_post_init: _,
    spdk_env_dpdk_post_fini: _,
    spdk_env_dpdk_external_init: _,
    spdk_iommu_is_enabled: _,
    spdk_zmalloc: _,
    spdk_free: _,
    spdk_mem_register: _,
    spdk_mem_unregister: _,
    spdk_vtophys: _,
    spdk_pci_addr_parse: _,
    spdk_nvme_transport_id_parse: _,
    spdk_nvme_ctrlr_get_default_ctrlr_opts: _,
    spdk_nvme_connect: _,
    spdk_nvme_probe: _,
    spdk_nvme_detach: _,
    spdk_nvme_detach_async: _,
    spdk_nvme_detach_poll_async: _,
    spdk_nvme_ctrlr_get_data: _,
    spdk_nvme_ctrlr_get_first_active_ns: _,
    spdk_nvme_ctrlr_get_next_active_ns: _,
    spdk_nvme_ctrlr_get_ns: _,
    spdk_nvme_ctrlr_reserve_cmb: _,
    spdk_nvme_ctrlr_map_cmb: _,
    spdk_nvme_ctrlr_unmap_cmb: _,
    spdk_nvme_ns_get_id: _,
    spdk_nvme_ns_get_sector_size: _,
    spdk_nvme_ns_get_num_sectors: _,
    spdk_nvme_ns_get_max_io_xfer_size: _,
    spdk_nvme_ns_get_flags: _,
    spdk_nvme_ns_get_data: _,
    spdk_nvme_ctrlr_get_default_io_qpair_opts: _,
    spdk_nvme_ctrlr_alloc_io_qpair: _,
    spdk_nvme_ctrlr_free_io_qpair: _,
    spdk_nvme_ns_cmd_read: _,
    spdk_nvme_ns_cmd_write: _,
    spdk_nvme_ns_cmd_flush: _,
    spdk_nvme_ns_cmd_read_ext: _,
    spdk_nvme_ns_cmd_write_ext: _,
    spdk_nvme_qpair_process_completions: _,
    spdk_nvme_ctrlr_process_admin_completions: _,
    spdk_nvme_ctrlr_reset: _,
    spdk_nvme_ctrlr_disconnect: _,
    spdk_nvme_ctrlr_get_admin_qp_failure_reason: _,
    spdk_nvme_ctrlr_cmd_admin_raw: _,
    spdk_nvme_qpair_get_id: _,
    spdk_nvme_ctrlr_reconnect_io_qpair: _,
    spdk_nvme_ctrlr_is_failed: _,
    spdk_nvme_qpair_get_failure_reason: _,
    spdk_nvme_ctrlr_register_timeout_callback: _,
    spdk_nvme_qpair_get_num_outstanding_reqs: _,
    spdk_thread_lib_init: _,
    spdk_thread_lib_fini: _,
    spdk_thread_create: _,
    spdk_set_thread: _,
    spdk_get_thread: _,
    spdk_thread_poll: _,
    spdk_thread_exit: _,
    spdk_thread_is_exited: _,
    spdk_thread_destroy: _,
    spdk_thread_send_msg: _,
    spdk_put_io_channel: _,
    spdk_subsystem_init: _,
    spdk_subsystem_load_config: _,
    spdk_subsystem_fini: _,
    spdk_rpc_set_state: _,
    spdk_bdev_open_ext: _,
    spdk_bdev_close: _,
    spdk_bdev_desc_get_bdev: _,
    spdk_bdev_get_io_channel: _,
    spdk_bdev_get_block_size: _,
    spdk_bdev_get_num_blocks: _,
    spdk_bdev_get_buf_align: _,
    spdk_bdev_has_write_cache: _,
    spdk_bdev_io_type_supported: _,
    spdk_bdev_read_blocks: _,
    spdk_bdev_write_blocks: _,
    spdk_bdev_flush_blocks: _,
    spdk_bdev_free_io: _,
    spdk_bdev_io_get_nvme_status: _,
    spdk_bdev_queue_io_wait: _,
    spdk_nvme_rdma_init_hooks: _,
    spdk_nvme_ctrlr_get_memory_domains: _,
    spdk_memory_domain_create: _,
    spdk_memory_domain_destroy: _,
    spdk_memory_domain_get_dma_device_type: _,
    spdk_memory_domain_get_dma_device_id: _,
    spdk_memory_domain_get_context: _,
    spdk_memory_domain_get_first: _,
    spdk_memory_domain_get_next: _,
    spdk_memory_domain_get_system_domain: _,
    spdk_memory_domain_set_translation: _,
    spdk_memory_domain_translate_data: _,
}

/// The table with a world.
pub type Bound<W> = devlib_spdk::Bound<W, &'static All>;

/// The table in `w`; `None`, said once, where this machine has no SPDK 26.01.
pub fn spdk<W: World>(w: &W) -> Option<Bound<W>> {
    match All::resolve(w) {
        Ok(sp) => Some(sp),
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            absent(&format!(
                "SPDK 26.01 is not installed, or a file of its set is not: {}",
                devlib_spdk::status(w)
            ));
            None
        }
        Err(other) => panic!("SPDK is installed and did not resolve: {other}"),
    }
}

/// Points standard input at `/dev/null`: the EAL under the env layer may write to descriptor
/// 0, and a test owns no terminal.
pub fn no_standard_input() {
    // SAFETY: a C string, and flags `open` knows.
    let null = unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_RDWR) };
    assert!(null >= 0, "/dev/null opens");
    // SAFETY: both descriptors are this process's own.
    assert_eq!(unsafe { libc::dup2(null, 0) }, 0);
    // SAFETY: the descriptor is this function's own, and not used again.
    unsafe { libc::close(null) };
}

/// Starts the env layer for a test: no huge pages, no PCI bus, 256 MiB, one core, nothing
/// shared with another process. Once per process.
pub fn start_env<W: World>(sp: &Bound<W>, name: &'static CStr) -> Env<W> {
    no_standard_input();
    let mut opts = abi::spdk_env_opts::sized();
    // SAFETY: the structure is zeros with its size set.
    unsafe { sp.spdk_env_opts_init(&raw mut opts) };
    opts.name = name.as_ptr();
    opts.core_mask = c"0x1".as_ptr();
    opts.shm_id = -1;
    opts.mem_size = 256;
    opts.no_pci = true;
    opts.no_huge = true;
    // SAFETY: the options came from `spdk_env_opts_init`, and each string lives for the
    // process; standard input is `/dev/null`; no other thread calls the library.
    unsafe { Env::init(sp, &opts) }.expect("spdk_env_init")
}
