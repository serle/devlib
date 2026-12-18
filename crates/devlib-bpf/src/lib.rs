//! libbpf, for devlib: BPF objects loaded, XDP programs attached, maps read and written, and
//! ring buffers read, each call a world call.
//!
//! libbpf is the library a program uses to put BPF programs into the kernel. An *object* is
//! an ELF file of programs and *maps* (tables the programs and the process share). An *XDP
//! program* runs on every frame an interface receives, before the kernel's stack, and decides
//! what becomes of it. One decision is to redirect the frame to an `AF_XDP` socket, which the
//! program finds in a map of sockets, an `XSKMAP`, by the receive queue the frame came in on.
//!
//! This crate loads the object, attaches the program and fills the map. It makes no socket:
//! an `AF_XDP` socket is the kernel's, so it is `worldports`' (`Net::xdp_umem`,
//! `Net::xdp_bind`), and the two meet at one call, [`XskMap::set`], which takes the socket
//! `worldports` made.
//!
//! ```no_run
//! use core::ops::ControlFlow;
//! use std::os::fd::AsFd;
//! use devlib_bpf::{Link, LinkSpec, Object, ObjectSpec, RingBuffer, RingBufferSpec, attached};
//!
//! /// The entries this program calls: nothing else of libbpf is resolved.
//! #[expect(non_snake_case, reason = "each field is named for its entry")]
//! #[devlib::table(library = devlib_bpf::Bpf)]
//! struct Steering {
//!     bpf_object__open_mem: _, bpf_map__set_max_entries: _, bpf_object__load: _,
//!     bpf_object__close: _, bpf_object__find_program_by_name: _,
//!     bpf_object__find_map_by_name: _, bpf_map__type: _, bpf_map__key_size: _,
//!     bpf_map__value_size: _, bpf_map__max_entries: _, bpf_map__update_elem: _,
//!     bpf_map__lookup_elem: _, bpf_map__delete_elem: _, bpf_map__fd: _,
//!     bpf_program__attach_xdp: _, bpf_link__destroy: _, bpf_xdp_query: _,
//!     ring_buffer__new: _, ring_buffer__free: _, ring_buffer__poll: _,
//! }
//!
//! # fn steer(object_bytes: &[u8], ifindex: u32, queues: u32, socket: &impl AsFd)
//! # -> Result<(), Box<dyn std::error::Error>> {
//! let w = worldports_host::Host;
//! let bpf = Steering::resolve(&w)?;
//!
//! // Load: the maps are made and every program passes the kernel's verifier, or the error
//! // hands the spec back, with the verifier's reasons in `log`. (A creation's error holds
//! // its spec, which borrows: `io::Error::from` drops the spec and keeps the reason.)
//! let mut log = vec![0_u8; 64 * 1024];
//! // SAFETY: the bytes are this program's own object file.
//! let object = unsafe {
//!     Object::new(&bpf, ObjectSpec {
//!         bytes: object_bytes,
//!         name: Some(c"steer"),
//!         sizes: &[(c"xsks", queues)],   // one slot per receive queue, known only now
//!         log: Some(&mut log),
//!     })
//!     .map_err(std::io::Error::from)?
//! };
//!
//! // Attach: from here the program sees every frame the interface receives.
//! let program = object.program(&bpf, c"steer")?;
//! // SAFETY: `ifindex` is the interface this program was given.
//! let link = unsafe { Link::new(&bpf, LinkSpec { program, ifindex }) }
//!     .map_err(std::io::Error::from)?;
//! let state = attached(&bpf, ifindex)?;
//! println!("native: {}, zero-copy: {}", state.is_native(), state.zero_copy());
//!
//! // Steer: the socket `worldports` bound to queue 0 goes in that queue's slot.
//! let xsks = object.xsk_map(&bpf, c"xsks")?;     // refuses a map that holds no sockets
//! xsks.set(&bpf, 0, socket)?;
//! // ... frames now arrive on the socket's receive ring: the data path is worldports' ...
//!
//! // Read a map: the count the program keeps for queue 0.
//! let mut count = [0_u8; 8];
//! object.map(&bpf, c"seen")?.lookup(&bpf, &0_u32.to_ne_bytes(), &mut count)?;
//! println!("steered: {}", u64::from_ne_bytes(count));
//!
//! // Read a ring buffer: the handler is given each record inside the poll.
//! let events = object.map(&bpf, c"events")?;
//! let mut reader = RingBuffer::new(&bpf, RingBufferSpec { map: events })
//!     .map_err(std::io::Error::from)?;
//! let mut handler = |record: &[u8]| {
//!     println!("{} bytes", record.len());
//!     ControlFlow::Continue(())
//! };
//! let given = reader.poll(&bpf, 100, &mut handler)?;   // waits up to 100 ms
//! # let _ = given;
//!
//! drop(reader);
//! xsks.clear(&bpf, 0)?;
//! link.detach()?;     // on a real port this may take a second and more
//! drop(object);
//! # Ok(())
//! # }
//! ```
//!
//! # What is here
//!
//! - [`Bpf`], the library, and the 24 entries of its catalogue: each is a method of a
//!   resolved table, told to the world, with the failures it lists askable by a test.
//! - [`abi`]: the C types the signatures name, and the kernel's numbers a call is given.
//!   [`codes`]: the host's error numbers and libbpf's own fourteen.
//! - Five owners. [`Object`] is a loaded object; [`Program`], [`Map`] and [`XskMap`] borrow
//!   it. [`Link`] is an attachment, [`RingBuffer`] a reader of a ring-buffer map. [`attached`]
//!   reads what an interface has attached and what its driver can do.
//!
//! # Callbacks
//!
//! libbpf calls the program in two places. A ring buffer's record callback runs inside
//! `ring_buffer__poll` and `ring_buffer__consume`, on the caller's thread, and nowhere else:
//! [`RingBuffer`] carries that as its shape, [`Inline`](devlib::lease::Inline), and hands
//! each record to a handler given to the poll. The printer (`libbpf_set_print`) is one
//! setting for the whole process, with no context word, and runs inside whichever call of
//! the library has something to say; it has no owner, and its row is called directly.
//!
//! # Which library a method calls
//!
//! Most methods here are safe and take the table to call through, `lib`. Each passes the
//! owner's pointer to the library `lib` was resolved from, so each rests on one premise:
//! **a world type resolves one copy of libbpf**, the one named in [`Bpf`], and every table
//! bound in a world of that type is a table of that copy. The host world keeps it: the name
//! resolves to one loaded library per process. A world that could bind two copies under one
//! type (a second link namespace) must give them two types. A simulated world hands out
//! pointers that are its own tokens, and validates each one it is given; it never
//! dereferences a pointer because a caller passed it.
//!
//! # What does not compile
//!
//! A socket goes into a map only through [`XskMap`], and the only way to one is
//! [`Object::xsk_map`], which checks the map's kind:
//!
//! ```compile_fail,E0624
//! fn any_map(map: devlib_bpf::Map<'_>) {
//!     let _ = devlib_bpf::XskMap::of(map); // refused: the constructor is the crate's own
//! }
//! ```
//!
//! What is found in an object borrows it, and an object is used by one thread at a time, so a
//! [`Map`] does not cross to another thread:
//!
//! ```compile_fail,E0277
//! fn elsewhere(map: devlib_bpf::Map<'static>) {
//!     std::thread::spawn(move || map.max_entries());
//! }
//! ```
//!
//! A [`Program`] or a [`RingBuffer`] used after its [`Object`] is dropped is refused the same
//! way; each type's page has the case.
//!
//! A record is the handler's for the one call: it cannot be kept.
//!
//! ```compile_fail,E0521
//! use core::ops::ControlFlow;
//! use devlib::Binds;
//! use devlib_bpf::{Bound, RingBuffer, ring_buffer__poll as Poll};
//! fn kept<'a, W: worldports::World, L: Binds<Poll>>(
//!     lib: &Bound<W, L>,
//!     reader: &mut RingBuffer<'_, W, devlib::lease::Inline<impl FnMut(&[u8]) -> ControlFlow<()>>>,
//! ) {
//! }
//! fn main() {}
//! #[allow(dead_code)]
//! fn case<W: worldports::World, L: Binds<Poll>>(lib: &Bound<W, L>, map: devlib_bpf::Map<'_>)
//! where
//!     L: Binds<devlib_bpf::bpf_map__fd> + Binds<devlib_bpf::ring_buffer__new> + Binds<devlib_bpf::ring_buffer__free>,
//! {
//!     let mut seen: Vec<&[u8]> = Vec::new();
//!     let mut handler = |record: &[u8]| {
//!         seen.push(record);
//!         ControlFlow::Continue(())
//!     };
//!     let mut reader = RingBuffer::new(lib, devlib_bpf::RingBufferSpec { map }).unwrap();
//!     let _ = reader.poll(lib, 0, &mut handler);
//! }
//! ```
//!
//! An object is not dropped while a reader of one of its maps lives.
//!
//! ```compile_fail,E0505
//! use core::ops::ControlFlow;
//! use devlib::Binds;
//! use devlib_bpf::{Bound, Object, RingBuffer, RingBufferSpec};
//! fn main() {}
//! #[allow(dead_code)]
//! fn case<W: worldports::World, L>(lib: &Bound<W, L>, object: Object<W>)
//! where
//!     L: Binds<devlib_bpf::bpf_map__fd> + Binds<devlib_bpf::ring_buffer__new> + Binds<devlib_bpf::ring_buffer__free>
//!         + Binds<devlib_bpf::ring_buffer__poll> + Binds<devlib_bpf::bpf_object__find_map_by_name>
//!         + Binds<devlib_bpf::bpf_map__type> + Binds<devlib_bpf::bpf_map__key_size>
//!         + Binds<devlib_bpf::bpf_map__value_size> + Binds<devlib_bpf::bpf_map__max_entries>,
//! {
//!     let map = object.map(lib, c"events").unwrap();
//!     let mut reader = RingBuffer::new(lib, RingBufferSpec { map }).unwrap();
//!     drop(object);
//!     let _ = reader.poll(lib, 0, &mut |_: &[u8]| ControlFlow::Continue(()));
//! }
//! ```
//!
//! A reader does not cross to another thread.
//!
//! ```compile_fail,E0277
//! use core::ops::ControlFlow;
//! use devlib::lease::Inline;
//! use devlib_bpf::RingBuffer;
//! fn main() {}
//! #[allow(dead_code)]
//! fn case<W: worldports::World>(reader: RingBuffer<'static, W, Inline<fn(&[u8]) -> ControlFlow<()>>>) {
//!     std::thread::spawn(move || drop(reader));
//! }
//! ```
//!
//! A handler cannot poll the reader that is running it.
//!
//! ```compile_fail,E0499
//! use core::ops::ControlFlow;
//! use devlib::Binds;
//! use devlib_bpf::{Bound, RingBuffer, RingBufferSpec};
//! fn main() {}
//! #[allow(dead_code)]
//! fn case<W: worldports::World, L>(lib: &Bound<W, L>, map: devlib_bpf::Map<'_>)
//! where
//!     L: Binds<devlib_bpf::bpf_map__fd> + Binds<devlib_bpf::ring_buffer__new> + Binds<devlib_bpf::ring_buffer__free>
//!         + Binds<devlib_bpf::ring_buffer__poll> + Binds<devlib_bpf::ring_buffer__consume>,
//! {
//!     let mut reader = RingBuffer::new(lib, RingBufferSpec { map }).unwrap();
//!     let again = &mut reader;
//!     let mut handler = |_: &[u8]| {
//!         let _ = again.consume(lib, &mut |_: &[u8]| ControlFlow::Continue(()));
//!         ControlFlow::Continue(())
//!     };
//!     let _ = reader.poll(lib, 0, &mut handler);
//! }
//! ```
//!
//! A socket map is not used after its object is dropped.
//!
//! ```compile_fail,E0505
//! use devlib::Binds;
//! use devlib_bpf::{Bound, Object};
//! fn main() {}
//! #[allow(dead_code)]
//! fn case<W: worldports::World, L>(lib: &Bound<W, L>, object: Object<W>, socket: &std::net::UdpSocket)
//! where
//!     L: Binds<devlib_bpf::bpf_object__find_map_by_name> + Binds<devlib_bpf::bpf_map__type>
//!         + Binds<devlib_bpf::bpf_map__key_size> + Binds<devlib_bpf::bpf_map__value_size>
//!         + Binds<devlib_bpf::bpf_map__max_entries> + Binds<devlib_bpf::bpf_map__update_elem>,
//! {
//!     let xsks = object.xsk_map(lib, c"xsks").unwrap();
//!     drop(object);
//!     let _ = xsks.set(lib, 0, socket);
//! }
//! ```
//!
//! # What needs a right
//!
//! Opening an object parses it in the process, and needs nothing. Loading asks the kernel:
//! without `CAP_BPF` (and `CAP_NET_ADMIN` for an XDP program) the load is refused with
//! `EPERM`. Attaching needs `CAP_NET_ADMIN` in the interface's network namespace.
//!
//! # Platform
//!
//! x86-64 Linux, kernel 7.0 or later, libbpf 1.0 or later (`libbpf.so.1`). Building for
//! another target is a compile error.

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!(
    "devlib-bpf speaks libbpf's ABI as x86-64 Linux lays it out: another target needs its own layouts checked first"
);

pub mod abi;
mod catalogue;
pub mod codes;
mod error;
mod library;
mod link;
mod map;
mod memory;
mod object;
mod ring_buffer;

pub use catalogue::{
    Always, Bound, Labelled, bpf_link__destroy, bpf_map__delete_elem, bpf_map__fd,
    bpf_map__initial_value, bpf_map__key_size, bpf_map__lookup_elem, bpf_map__map_flags,
    bpf_map__max_entries, bpf_map__set_max_entries, bpf_map__type, bpf_map__update_elem,
    bpf_map__value_size, bpf_object__close, bpf_object__find_map_by_name,
    bpf_object__find_program_by_name, bpf_object__load, bpf_object__open_mem,
    bpf_program__attach_xdp, bpf_xdp_query, libbpf_set_print, ring_buffer__consume,
    ring_buffer__free, ring_buffer__new, ring_buffer__poll,
};
pub use error::{CallError, CreateError, MapError};
pub use library::{Bpf, status};
pub use link::{Attached, Link, LinkSpec, attached};
pub use map::{Map, ShareXdpSockets, XskMap};
pub use memory::{BPF_F_MMAPABLE, BPF_F_SEGV_ON_FAULT, MapMemory};
pub use object::{Object, ObjectSpec, Program};
pub use ring_buffer::{RingBuffer, RingBufferSpec};
