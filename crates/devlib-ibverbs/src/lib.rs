//! libibverbs, the RDMA verbs library, for devlib: the library and its version nodes
//! ([`Ibverbs`]), its entries as world calls (one type and one method per C function, and
//! per function a provider keeps in an open device, on [`Bound`]), its C types ([`abi`]), and
//! the owners of what the library makes, each owned and counted where other objects are made
//! from it: an open device ([`Device`]), a protection domain ([`Pd`]), a completion channel
//! ([`CompChannel`]), a completion queue ([`Cq`]), a shared receive queue ([`Srq`]), a queue pair
//! ([`Qp`], connected to its peer by [`Qp::connect`]), a memory registration over a range the
//! caller keeps ([`Mr`]), a type 2 memory window bound by work requests ([`Mw`], its next key
//! from [`inc_rkey`]), and a completion queue with everything lent through it
//! ([`Completions`]).
//!
//! A consumer declares the entries it needs as a table, and calls them as methods of what
//! `resolve` answers:
//!
//! ```no_run
//! use core::ffi::c_int;
//!
//! use devlib::{LoadError, Version};
//! use worldports::World;
//!
//! #[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:verbs" = Version::node("IBVERBS_1.1")))]
//! struct Devices {
//!     ibv_get_device_list: _,
//!     ibv_free_device_list: _,
//! }
//!
//! /// How many RDMA devices the host lists.
//! fn devices<W: World>(w: &W) -> Result<c_int, LoadError> {
//!     let verbs = Devices::resolve(w)?;
//!     let mut count = 0;
//!     // SAFETY: `count` is valid for the write, and the list is freed once, below.
//!     let list = unsafe { verbs.ibv_get_device_list(&raw mut count) };
//!     if !list.is_null() {
//!         // SAFETY: the list came from the call above and is not used again.
//!         unsafe { verbs.always().ibv_free_device_list(list) };
//!     }
//!     Ok(count)
//! }
//! ```
//!
//! `resolve` never waits: while another thread of the same world binds the library or resolves
//! the same table, it answers [`LoadError::NotYet`](devlib::LoadError::NotYet), which says to
//! ask again and is no refusal. `resolve_by` waits, until a deadline on the world's clock.
//!
//! # The data path
//!
//! `ibv_post_send`, `ibv_post_recv`, `ibv_post_srq_recv`, `ibv_poll_cq` and
//! `ibv_req_notify_cq` are not functions of the library: the header writes each as a call
//! through a pointer the provider keeps in the open device. Here each is an entry like any
//! other (`post_send`, `post_recv`, `post_srq_recv`, `poll_cq`, `req_notify_cq`), held in a
//! table that is read from one open device, once, and then called as often as needed:
//!
//! ```no_run
//! use core::ffi::c_int;
//!
//! use devlib_ibverbs::{Bound, abi};
//! use worldports::World;
//!
//! #[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
//! struct Ops {
//!     post_send: _,
//!     post_recv: _,
//!     poll_cq: _,
//! }
//!
//! /// Takes up to `wcs.len()` completions from `cq`.
//! ///
//! /// # Safety
//! ///
//! /// `cq` is a live queue of the device `ops` was read from.
//! unsafe fn completions<W: World>(
//!     ops: &Bound<W, Ops>,
//!     cq: *mut abi::ibv_cq,
//!     wcs: &mut [abi::ibv_wc],
//! ) -> c_int {
//!     let room = c_int::try_from(wcs.len()).unwrap_or(c_int::MAX);
//!     // SAFETY: the caller's contract; `wcs` has room for `room` completions.
//!     unsafe { ops.poll_cq(cq, room, wcs.as_mut_ptr()) }
//! }
//! ```
//!
//! `verbs.resolve_for::<Ops>(context)` reads the table, where `verbs` is any table of this
//! library resolved in the world. The table is a few pointers and is `Copy`; calling through
//! it allocates nothing, and so does reading it once the world has read one (the first read
//! in a world looks up the entries found once for the process).
//!
//! **A table belongs to the device it was read from, and no type says so.** The header reads
//! `qp->context->ops` at every call, so it cannot call one provider with another's queue; a
//! table read once can. Keep the table in the struct that holds the device and whatever was
//! made on it, pass a slot only objects of that device, and drop the table with the device:
//! with two devices of different providers open, `ops_of_a.post_send(qp_of_b, ..)` jumps into
//! the wrong provider. The header's `ibv_query_port`, which picks between a
//! slot (`query_port`) and the exported function, is the call `port_attr`.
//!
//! # Completions: values from the queue
//!
//! libibverbs calls no function of the program's when a request ends. A request carries a
//! number (`wr_id`), and the device hands it back in a record the program reads from the
//! completion queue. The memory a request names is the device's from the post until that
//! record is read: it is **leased**.
//!
//! [`Completions`] owns a [`Cq`] and holds that together. A post takes registered memory by
//! value (an [`Mr`], a [`Tagged`] one with a word of the program's beside it, or any
//! [`CardBuffer`]) and keeps it in the custody table `Completions` owns; the lease's key is the
//! `wr_id`; [`poll`](Completions::poll) reads the queue and [`next`](Completions::next) hands
//! the memory back with its record, once.
//!
//! ```no_run
//! # use devlib::Binds;
//! # use devlib::lease::Leases;
//! # use devlib::lease::Ended;
//! # use devlib_ibverbs::{Bound, Completion, Completions, Cq, Mr, Qp, abi, poll_cq, post_recv};
//! # unsafe fn receive<W: worldports::World, L: Binds<post_recv> + Binds<poll_cq>>(
//! #     ops: &Bound<W, L>, cq: Cq<W>, region: Mr<W>,
//! #     pair: impl FnOnce(&Cq<W>) -> Qp<W>,
//! # ) -> Result<(), Box<dyn std::error::Error>> {
//! // Room for 64 requests; each completes with a record, an `ibv_wc`, and whose word it is.
//! // SAFETY: no pair names the queue yet, and every request on it goes through `done`.
//! let done = unsafe { Completions::new(cq, Leases::<Mr<W>, 64, Completion>::new()) };
//! let qp = pair(done.cq()); // a `QpSpec` with `send_cq` and `recv_cq` the queue
//! // SAFETY: `ops` was read for the queue's device.
//! unsafe { done.recv(ops, &qp, region) }.map_err(|refused| refused.to_string())?;
//! loop {
//!     // SAFETY: as above.
//!     unsafe { done.poll(ops) }.map_err(std::io::Error::from_raw_os_error)?;
//!     if let Some((region, record)) = done.next() {
//!         assert_eq!(record.ended, Ended::Device);
//!         assert_eq!(record.wc.status, abi::ibv_wc_status::SUCCESS);
//!         let _received = record.wc.byte_len; // and `region` is the program's again
//!         break;
//!     }
//! }
//! # Ok(())
//! # }
//! ```
//!
//! This is the library's own shape, so it costs one table slot beyond `ibv_poll_cq`. A queue
//! pair destroyed with requests out answers nothing for them: move it to the error state
//! first and poll, and each comes back flushed. The rows stay as they are for a program that
//! keeps its own `wr_id`.
//!
//! # Parents are counted
//!
//! What other objects are made from is counted: a [`Device`], a [`Pd`], a [`CompChannel`], a
//! [`Cq`] and an [`Srq`] are `Clone`, and each object made from one holds a count of it. So the
//! program drops them in any order, and a parent's undo runs when its last count goes:
//!
//! ```no_run
//! # use devlib_ibverbs::{Device, Pd};
//! # fn any_order<W: worldports::World>(device: Device<W>, pd: Pd<W>) {
//! drop(device); // the domain holds a count: the device stays open
//! assert_eq!(pd.device().counts(), 1);
//! drop(pd); // the domain is freed, then the device is closed
//! # }
//! ```
//!
//! A count is paid when a child is made and when it is dropped, never per request. An explicit
//! end (`close`, `destroy`, `deregister`) refuses with `EBUSY` while another count is held, and
//! hands the value back.
//!
//! # What is not offered
//!
//! - **Imported objects** (`ibv_import_device`, `ibv_import_pd`, `ibv_import_mr`): an import
//!   is the same kernel object as the exporter's, not a count of it. Measured on mlx5, an
//!   imported registration answers the exporter's keys, and the importer's `ibv_dereg_mr`
//!   destroys the object for both: the exporter's own deregistration then answers `ENOENT`
//!   (only `ibv_unimport_mr` leaves it). A process that receives memory registers it in its
//!   own context instead.
//! - **`ibv_rereg_mr`**: a registration changes only by deregistering and registering again.
//! - **Type 1 memory windows**: only type 2, bound by a work request on one pair.
//!
//! # What does not compile
//!
//! One value owns a registration, and one a queue pair: there is no second.
//!
//! ```compile_fail,E0599
//! fn second<W: worldports::World>(mr: &devlib_ibverbs::Mr<W>) -> devlib_ibverbs::Mr<W> {
//!     mr.clone()
//! }
//! ```
//!
//! ```compile_fail,E0599
//! fn second<W: worldports::World>(qp: &devlib_ibverbs::Qp<W>) -> devlib_ibverbs::Qp<W> {
//!     qp.clone()
//! }
//! ```
//!
//! Deregistering ends the registration, and its keys with it.
//!
//! ```compile_fail,E0382
//! fn key<W: worldports::World>(mr: devlib_ibverbs::Mr<W>) -> u32 {
//!     let _ = mr.deregister();
//!     mr.rkey()
//! }
//! ```
//!
//! Memory lent to a request is moved into the queue's [`Completions`], and comes back only
//! from `next()`: it cannot be used meanwhile.
//!
//! ```compile_fail,E0382
//! use devlib::Binds;
//! use devlib_ibverbs::{Bound, Completions, Mr, Qp, post_recv};
//!
//! unsafe fn touched<W: worldports::World, L: Binds<post_recv>>(
//!     ops: &Bound<W, L>, done: &Completions<W, Mr<W>, 8>, qp: &Qp<W>, region: Mr<W>,
//! ) -> u32 {
//!     let _ = unsafe { done.recv(ops, qp, region) };
//!     region.lkey()
//! }
//! ```
//!
//! A slot is read from an open device, so it is held only by a table that says which kind of
//! handle it is read from.
//!
//! ```compile_fail,E0277
//! #[devlib::table(library = devlib_ibverbs::Ibverbs)]
//! struct Ops {
//!     post_send: _,
//! }
//! ```
//!
//! Registering is `unsafe`: the range must stay mapped until the registration is gone, which no
//! type here can see.
//!
//! ```compile_fail,E0133
//! use devlib::Binds;
//! use devlib_ibverbs::{Bound, Mr, MrSpec, ibv_dereg_mr, ibv_reg_mr};
//!
//! fn register<'a, W: worldports::World, T: Binds<ibv_reg_mr> + Binds<ibv_dereg_mr>>(
//!     lib: &Bound<W, T>,
//!     spec: MrSpec<'a, W>,
//! ) {
//!     let _ = Mr::<W>::register(lib, spec);
//! }
//! ```
//!
//! Each of these compiles once put right:
//!
//! ```no_run
//! fn key<W: worldports::World>(mr: devlib_ibverbs::Mr<W>) -> u32 {
//!     let key = mr.rkey();
//!     let _ = mr.deregister();
//!     key
//! }
//!
//! #[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut devlib_ibverbs::abi::ibv_context))]
//! struct Ops {
//!     post_send: _,
//! }
//! ```
//!
//! Every entry is unsafe, as the C functions are: the library checks little, and a stale
//! pointer is undefined behaviour. The owners here make the calls they wrap sound: each holds
//! a count of what it was made from.
//!
//! No entry is called in a forked child: the child shares the parent's command descriptor, so
//! an owner dropped there calls nothing (each records the process that made it, by its pidfs
//! inode), and its explicit end answers `EPERM`. Registered memory stays whole in a parent that
//! forks where `ibv_is_fork_initialized` answers `UNNEEDED` (the kernel copies pinned pages at
//! once), or after `ibv_fork_init`, called before anything else of the library.
//!
//! A table's floor written as a release covers no entry: this library numbers its version
//! nodes apart from its releases (`IBVERBS_1.13` came in rdma-core 35), so a release says
//! nothing of a node.
//!
//! ```compile_fail,E0080
//! #[devlib::table(library = devlib_ibverbs::Ibverbs, requires("rdma:fork" = devlib::Version::release("2.0")))]
//! struct Fork {
//!     ibv_is_fork_initialized: _,
//! }
//! ```
//!
//! # Platform
//!
//! x86-64 Linux only: the types of [`abi`] are laid out as rdma-core's `infiniband/verbs.h` lays them out
//! there, which the crate's tests check against the installed headers. Building for another
//! target is a compile error, until its layouts are checked the same way.

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!(
    "devlib-ibverbs speaks libibverbs' ABI as x86-64 Linux lays it out: another target needs its own layouts checked first"
);

pub mod abi;
mod async_event;
mod bind;
mod catalogue;
pub mod codes;
mod comp_channel;
mod completion;
mod completions;
mod connect;
mod cq;
mod device;
mod dm;
mod dm_mr;
mod error;
mod facts;
mod inline;
mod library;
mod mr;
mod mw;
mod peer_addr;
mod provider;
mod qp;
mod slots;
mod srq;

pub use async_event::{AsyncEvent, Concerns};
pub use bind::Windowed;
pub use catalogue::{
    _ibv_query_gid_ex, Always, Bound, Labelled, advise_mr, alloc_dm, alloc_mw, dealloc_mw, free_dm,
    ibv_ack_async_event, ibv_ack_cq_events, ibv_alloc_pd, ibv_close_device, ibv_create_ah,
    ibv_create_comp_channel, ibv_create_cq, ibv_create_qp, ibv_create_srq, ibv_dealloc_pd,
    ibv_dereg_mr, ibv_destroy_ah, ibv_destroy_comp_channel, ibv_destroy_cq, ibv_destroy_qp,
    ibv_destroy_srq, ibv_fork_init, ibv_free_device_list, ibv_get_async_event, ibv_get_cq_event,
    ibv_get_device_guid, ibv_get_device_list, ibv_get_device_name, ibv_get_pkey_index,
    ibv_is_fork_initialized, ibv_modify_qp, ibv_modify_srq, ibv_open_device, ibv_query_device,
    ibv_query_gid, ibv_query_pkey, ibv_query_port, ibv_query_qp, ibv_query_srq, ibv_reg_dmabuf_mr,
    ibv_reg_mr, ibv_reg_mr_iova2, ibv_resize_cq, memcpy_from_dm, memcpy_to_dm, poll_cq, port_attr,
    post_recv, post_send, post_srq_recv, query_device_ex, query_port, reg_dm_mr, req_notify_cq,
};
pub use comp_channel::CompChannel;
pub use completion::Completion;
pub use completions::{CardBuffer, Completions, Tagged};
pub use connect::{ConnectError, ConnectSpec};
pub use cq::{Cq, CqSpec};
pub use device::{Device, Pd};
pub use dm::{COPY_GRANULE, CopyError, Dm};
pub use dm_mr::{DmMr, DmMrSpec};
pub use error::{CreateError, DestroyError};
pub use facts::{Facts, LinkLayer, PortFacts, Provider};
pub use library::{Ibverbs, status};
pub use mr::{Granted, Mr, MrSpec, Range, ReadOnly, ReadWrite};
pub use mw::{Mw, inc_rkey};
pub use peer_addr::{PeerAddr, PeerAddrError};
pub use provider::{DeadPeer, ProviderFacts, WINDOW_TAG_BITS};
pub use qp::{Qp, QpSpec};
pub use srq::{Srq, SrqSpec};
