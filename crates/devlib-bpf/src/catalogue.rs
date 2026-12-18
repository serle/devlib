//! libbpf's entries, as world calls: an object opened from bytes and loaded, its programs and
//! maps found by name, a map's shape and its entries, a program attached to an interface by a
//! link, what an interface has attached, a ring buffer read, and the printer.
//!
//! Every signature is the one in `bpf/libbpf.h` of libbpf 1.6. An entry fails in one of two
//! ways: it answers a negated code, or it answers a null pointer with the code in `errno`.
//! The code is the host's error number or one of libbpf's own, from 4000 up. `errno` after a
//! call that did not fail means nothing: a load that succeeded left 95 there.
//!
//! No entry here answers a descriptor the program must close: every kernel object is reached
//! through a handle, and each handle is ended by an entry.

#![expect(
    non_snake_case,
    reason = "each method keeps its C name, double underscore and all, so the headers read across"
)]

use core::ffi::{c_char, c_int, c_void};

use crate::abi;
use crate::library::Bpf;

devlib::catalogue! {
    // SAFETY: every signature is the one `bpf/libbpf.h` of libbpf 1.6.3 declares; every node
    // is the symbol's default version in the installed library (`nm -D`), as the crate's
    // `symbols` test asks again; and every failure is as libbpf 1.6.3's `libbpf.c`, `ringbuf.c`
    // and `netlink.c` say, each code marked in its row's doc as seen on this library or read.
    unsafe library: Bpf,
    file: "libbpf.so.1",
    codes: crate::codes,
    dispatchers: {
        // The sample callback has one call site, `ringbuf_process_ring`, reached from the
        // poll and the consume and from nothing else; a freed reader calls nothing.
        RingBuffer: { handle: abi::ring_buffer, delivery: inline, thread: caller,
                      at_destroy: never, inside: [] },
    },
    functions: {
        /// Replaces the printer, the function libbpf gives every line it would write to
        /// standard error, and answers the one that was set. Null turns printing off. The
        /// first answer is libbpf's own printer, which is not null.
        ///
        /// The printer is one setting for the whole process and has no context word. It is
        /// called from inside any later call of the library, on that call's thread
        /// (`runs_in: any_call`), and no owner dispatches it.
        ///
        /// # Safety
        ///
        /// No other thread is inside libbpf. `fn_` is sound to call from any thread that calls
        /// the library, for as long as it is set, and does not unwind.
        libbpf_set_print: {
            node: "LIBBPF_0.0.1",
            signature: unsafe extern "C" fn(fn_: Option<abi::libbpf_print_fn_t>) -> Option<abi::libbpf_print_fn_t>,
            fails: never, on: none, moves_ownership: false,
            calls_back: { with: fn_, times: many, runs_in: any_call },
        },

        /// Parses a BPF object from `obj_buf_sz` bytes: its programs and its map definitions.
        /// Nothing is in the kernel yet, and a map's length may still be set. Null on failure,
        /// with `errno` set: `EINVAL` for a null buffer, no bytes, or options whose `sz` the
        /// library does not accept (seen); `FORMAT` for bytes that are no BPF object (seen);
        /// `LIBELF` and `ENDIAN` are the header's word.
        ///
        /// The bytes are copied: the buffer may go as soon as the call returns. A name longer
        /// than 15 bytes is cut, not refused.
        ///
        /// # Safety
        ///
        /// `obj_buf` is valid for reads of `obj_buf_sz` bytes, and they are an object the
        /// caller trusts: libbpf parses them with libelf and does not defend against a hostile
        /// file. `opts` is null or valid for reads; its `object_name` is null or a C string,
        /// which is copied; its `kernel_log_buf` is kept, and is written by the object's load:
        /// it is valid for writes of `kernel_log_size` bytes, and read by nobody, until
        /// `bpf_object__load` has returned. The object is closed once, with
        /// `bpf_object__close`.
        bpf_object__open_mem: {
            node: "LIBBPF_0.0.6",
            signature: unsafe extern "C" fn(
                obj_buf: *const c_void, obj_buf_sz: usize, opts: *const abi::bpf_object_open_opts,
            ) -> *mut abi::bpf_object,
            fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM],
            misuse: [EINVAL, FORMAT, LIBELF, ENDIAN],
            on: none, moves_ownership: true,
        },

        /// Creates the object's maps and loads its programs, each through the kernel's
        /// verifier. 0, or a negated code: `EPERM`, the process may not load programs (seen,
        /// with no capability); `EACCES`, the verifier refused a program, and its reasons are
        /// in the log buffer the object was opened with (seen); `ENOSPC`, that buffer is too
        /// small for the log (seen); `EINVAL`, a second load, whatever the first answered
        /// (seen). `RELOC` and `ENOMEM` are read.
        ///
        /// A load whose type information the kernel refuses still answers 0: libbpf says so
        /// through the printer, at the warning level, and loads without it.
        ///
        /// # Safety
        ///
        /// `obj` is an open object, used by this thread alone. After a failure it is good for
        /// `bpf_object__close` and for nothing else.
        bpf_object__load: {
            node: "LIBBPF_0.0.1",
            signature: unsafe extern "C" fn(obj: *mut abi::bpf_object) -> c_int,
            fails: { code: negated_errno }, environmental: [EPERM, EACCES, ENOMEM, RELOC],
            misuse: [EINVAL, ENOSPC],
            on: obj, moves_ownership: true,
        },

        /// Closes the object: its maps and programs are released by the process, and every
        /// handle found in it is dead. A program still attached through a link stays attached
        /// until the link goes (seen). Null is allowed and does nothing.
        ///
        /// # Safety
        ///
        /// `obj` is null or an open object. Neither it nor any program or map of it is used
        /// again.
        bpf_object__close: {
            node: "LIBBPF_0.0.1",
            signature: unsafe extern "C" fn(obj: *mut abi::bpf_object),
            fails: never, on: obj, moves_ownership: true, undoes: true,
        },

        /// The object's program of that name. Null, with `ENOENT`, where it has none (seen).
        ///
        /// # Safety
        ///
        /// `obj` is an open object, and not null: libbpf 1.6.3 dies on a null one. `name` is a
        /// C string. The program lives as long as the object.
        bpf_object__find_program_by_name: {
            node: "LIBBPF_0.0.7",
            signature: unsafe extern "C" fn(
                obj: *const abi::bpf_object, name: *const c_char,
            ) -> *mut abi::bpf_program,
            fails: { sentinel: NULL, code: errno }, misuse: [ENOENT],
            on: obj, moves_ownership: false,
        },

        /// The object's map of that name. Null, with `ENOENT`, where it has none (seen).
        ///
        /// # Safety
        ///
        /// `obj` is an open object and `name` a C string. The map lives as long as the object.
        bpf_object__find_map_by_name: {
            node: "LIBBPF_0.0.1",
            signature: unsafe extern "C" fn(
                obj: *const abi::bpf_object, name: *const c_char,
            ) -> *mut abi::bpf_map,
            fails: { sentinel: NULL, code: errno }, misuse: [ENOENT],
            on: obj, moves_ownership: false,
        },

        /// Sets the map's length, before its object is loaded: 0, also for a length of 0,
        /// which the load then judges. `-EBUSY` once the object is loaded (seen).
        ///
        /// # Safety
        ///
        /// `map` is a map of an open object, and not null.
        bpf_map__set_max_entries: {
            node: "LIBBPF_0.1.0",
            signature: unsafe extern "C" fn(map: *mut abi::bpf_map, max_entries: u32) -> c_int,
            fails: { code: negated_errno }, misuse: [EBUSY],
            on: map, moves_ownership: false,
        },

        /// The map's descriptor, which the object owns and closes: `ring_buffer__new` takes
        /// it. A bare -1 before the object is loaded, and `-EINVAL` for a null map (read).
        ///
        /// # Safety
        ///
        /// `map` is null or a map of an open object. The descriptor is not closed, and not
        /// used once the object is.
        bpf_map__fd: {
            node: "LIBBPF_0.0.1",
            signature: unsafe extern "C" fn(map: *const abi::bpf_map) -> c_int,
            fails: { sentinel: -1, code: negated_errno }, misuse: [EINVAL, FAILED],
            on: map, moves_ownership: false,
        },

        /// The flags the map was declared with: `BPF_F_MMAPABLE` (1 << 10) among them.
        ///
        /// # Safety
        ///
        /// `map` is a map of an open object, and not null.
        bpf_map__map_flags: {
            node: "LIBBPF_0.1.0",
            signature: unsafe extern "C" fn(map: *const abi::bpf_map) -> u32,
            fails: never, on: map, moves_ownership: false,
        },

        /// The map's memory as libbpf maps it: for an arena, the pages the process shares with
        /// the map's programs, mapped at load and unmapped when the object is closed; null for
        /// a map libbpf does not map. `psize` is written the size of the initial values: for
        /// an arena, of the object's arena globals (0 with none, seen), not of the arena.
        ///
        /// # Safety
        ///
        /// `map` is a map of a loaded object, and not null; `psize` is valid for a write. The
        /// memory is not used once the object is closed.
        bpf_map__initial_value: {
            node: "LIBBPF_0.5.0",
            signature: unsafe extern "C" fn(map: *const abi::bpf_map, psize: *mut usize) -> *mut c_void,
            fails: never, on: map, moves_ownership: false,
        },

        /// The map's kind.
        ///
        /// # Safety
        ///
        /// `map` is a map of an open object, and not null: libbpf 1.6.3 dies on a null one.
        bpf_map__type: {
            node: "LIBBPF_0.1.0",
            signature: unsafe extern "C" fn(map: *const abi::bpf_map) -> abi::bpf_map_type,
            fails: never, on: map, moves_ownership: false,
        },

        /// The size of the map's keys, in bytes.
        ///
        /// # Safety
        ///
        /// `map` is a map of an open object, and not null.
        bpf_map__key_size: {
            node: "LIBBPF_0.1.0",
            signature: unsafe extern "C" fn(map: *const abi::bpf_map) -> u32,
            fails: never, on: map, moves_ownership: false,
        },

        /// The size of the map's values, in bytes.
        ///
        /// # Safety
        ///
        /// `map` is a map of an open object, and not null.
        bpf_map__value_size: {
            node: "LIBBPF_0.1.0",
            signature: unsafe extern "C" fn(map: *const abi::bpf_map) -> u32,
            fails: never, on: map, moves_ownership: false,
        },

        /// The map's length: its entries, or for a ring buffer its bytes.
        ///
        /// # Safety
        ///
        /// `map` is a map of an open object, and not null.
        bpf_map__max_entries: {
            node: "LIBBPF_0.1.0",
            signature: unsafe extern "C" fn(map: *const abi::bpf_map) -> u32,
            fails: never, on: map, moves_ownership: false,
        },

        /// Writes one entry of the map. 0, or a negated code. libbpf checks the two sizes
        /// against the map first: `EINVAL` for a wrong one (seen), and for flags the kernel
        /// does not know (seen). `E2BIG`: a key at or past an array's or a socket map's
        /// length (seen), or a full hash map (read). `EEXIST`: `BPF_NOEXIST` on an entry
        /// that exists, which every slot of an array does (seen). `ENOENT`: `BPF_EXIST` on a
        /// missing key (read), and any write before the object is loaded (seen). Into a
        /// socket map the value is a descriptor: `EBADF` for a closed one, `ENOTSOCK` for one
        /// that is no socket, `EOPNOTSUPP` for a socket that is no `AF_XDP` socket (all
        /// seen). `EFAULT` for a null key or value (seen).
        ///
        /// # Safety
        ///
        /// `map` is a map of an open object, and not null. `key` and `value` are valid for
        /// reads of the sizes given.
        bpf_map__update_elem: {
            node: "LIBBPF_0.8.0",
            signature: unsafe extern "C" fn(
                map: *const abi::bpf_map, key: *const c_void, key_sz: usize,
                value: *const c_void, value_sz: usize, flags: u64,
            ) -> c_int,
            fails: { code: negated_errno }, environmental: [ENOMEM, E2BIG],
            observed: [EEXIST, ENOENT], misuse: [EINVAL, EFAULT, EBADF, ENOTSOCK, EOPNOTSUPP],
            on: map, moves_ownership: false,
        },

        /// Reads one entry of the map into `value`. 0, or a negated code: `ENOENT` for a key
        /// the map lacks, past an array's end included (seen); `EOPNOTSUPP` for a socket map,
        /// which the process cannot read (seen); `EINVAL` for a wrong size (seen). A failed
        /// read stores nothing (seen).
        ///
        /// # Safety
        ///
        /// `map` is a map of an open object, and not null. `key` is valid for reads and
        /// `value` for writes of the sizes given.
        bpf_map__lookup_elem: {
            node: "LIBBPF_0.8.0",
            signature: unsafe extern "C" fn(
                map: *const abi::bpf_map, key: *const c_void, key_sz: usize,
                value: *mut c_void, value_sz: usize, flags: u64,
            ) -> c_int,
            fails: { code: negated_errno }, observed: [ENOENT],
            misuse: [EINVAL, EOPNOTSUPP, EFAULT],
            on: map, moves_ownership: false, refused_writes: nothing,
        },

        /// Deletes one entry of the map. 0, or a negated code. A socket map answers 0 whether
        /// the slot held a socket or not, and `EINVAL` past its end; an array always answers
        /// `EINVAL`, since its slots cannot be deleted (all seen). `ENOENT` is a hash map's
        /// missing key (read).
        ///
        /// # Safety
        ///
        /// `map` is a map of an open object, and not null. `key` is valid for reads of the
        /// size given.
        bpf_map__delete_elem: {
            node: "LIBBPF_0.8.0",
            signature: unsafe extern "C" fn(
                map: *const abi::bpf_map, key: *const c_void, key_sz: usize, flags: u64,
            ) -> c_int,
            fails: { code: negated_errno }, observed: [ENOENT], misuse: [EINVAL],
            on: map, moves_ownership: false,
        },

        /// Attaches an XDP program to an interface, by a link: the program runs on every
        /// frame the interface receives until the link is destroyed or the process ends. The
        /// kernel picks the mode, native where the driver has it; `bpf_xdp_query` says which.
        /// Null on failure, with `errno` set: `EBUSY`, the interface already has a program in
        /// that mode, anyone's (seen); `EINVAL`, no such interface, or a program whose object
        /// did not load (seen). `EPERM`, `ENOMEM` and `EOPNOTSUPP` are read.
        ///
        /// It may take long, and the port's carrier may drop while it does: a native attach
        /// took 10 to 40 ms on a veth pair, 70 to 145 ms on an E810 and 1.3 to 1.4 s on a
        /// ConnectX-6 Lx.
        ///
        /// # Safety
        ///
        /// `prog` is a program of a loaded object, and not null: libbpf 1.6.3 dies on a null
        /// one. `ifindex` names the interface the caller means, in the calling thread's
        /// network namespace. The link is destroyed once, with `bpf_link__destroy`; it may
        /// outlive the object.
        bpf_program__attach_xdp: {
            node: "LIBBPF_0.1.0",
            signature: unsafe extern "C" fn(
                prog: *const abi::bpf_program, ifindex: c_int,
            ) -> *mut abi::bpf_link,
            fails: { sentinel: NULL, code: errno },
            environmental: [EBUSY, EPERM, ENOMEM, EOPNOTSUPP], misuse: [EINVAL],
            on: prog, moves_ownership: true, may_wait: true,
        },

        /// Detaches the link's program and frees the link: it is freed whatever the call
        /// answers (read). It answered 0 every time it was run, for a null link too; a negated
        /// code is that of closing the link's descriptor. It may take as long
        /// as the attach did. A forked child that still holds the link's descriptor keeps the
        /// program attached until it ends (seen).
        ///
        /// # Safety
        ///
        /// `link` is null or a live link, and is not used again.
        bpf_link__destroy: {
            node: "LIBBPF_0.0.4",
            signature: unsafe extern "C" fn(link: *mut abi::bpf_link) -> c_int,
            fails: { code: negated_errno },
            on: link, moves_ownership: true, undoes: true, may_wait: true,
        },

        /// What an interface has attached and what its driver can do, stored through `opts`.
        /// 0, or a negated code: `ENODEV` for an interface that does not exist, and `ERANGE`
        /// for interface 0 (both seen, each with every field after `sz` stored as 0). The other
        /// three are those of the netlink socket it opens (read).
        ///
        /// # Safety
        ///
        /// `opts` is valid for reads and writes, with `sz` its size.
        bpf_xdp_query: {
            node: "LIBBPF_0.7.0",
            signature: unsafe extern "C" fn(
                ifindex: c_int, flags: c_int, opts: *mut abi::bpf_xdp_query_opts,
            ) -> c_int,
            fails: { code: negated_errno },
            environmental: [ENODEV, EMFILE, ENOBUFS, ENOMEM], misuse: [ERANGE],
            on: none, moves_ownership: false, refused_writes: nothing,
        },

        /// Makes a reader of the ring-buffer map behind `map_fd`: the map is mapped into the
        /// process, and `sample_cb` is called with `ctx` for each record a later poll or
        /// consume finds. Null on failure, with `errno` set: `EINVAL` for a map that is no
        /// ring buffer (seen) and for options the library does not accept; `EBADF` for a
        /// descriptor that is not open (seen); the others are those of the mapping and of the
        /// event descriptor it makes (read).
        ///
        /// # Safety
        ///
        /// `map_fd` is a map's descriptor and stays open while the reader lives. `sample_cb`
        /// and `ctx` are sound to call, on the thread that polls, until the reader is freed;
        /// the callback does not unwind, and does not free the reader. `opts` is null or
        /// valid for reads. The reader is freed once, with `ring_buffer__free`.
        ring_buffer__new: {
            node: "LIBBPF_0.0.9",
            signature: unsafe extern "C" fn(
                map_fd: c_int, sample_cb: abi::ring_buffer_sample_fn, ctx: *mut c_void,
                opts: *const abi::ring_buffer_opts,
            ) -> *mut abi::ring_buffer,
            fails: { sentinel: NULL, code: errno }, environmental: [ENOMEM, EMFILE, ENFILE],
            misuse: [EINVAL, EBADF],
            // a context is passed on, never written through
            on: none, moves_ownership: true, refused_writes: nothing,
            calls_back: { with: sample_cb, context: ctx, times: many, runs_in: RingBuffer },
            takes: { arg: map_fd, when: never },
        },

        /// Frees the reader and unmaps its ring. No callback runs, and records not yet read
        /// stay in the map. Null is allowed and does nothing.
        ///
        /// # Safety
        ///
        /// `rb` is null or a live reader, not inside a poll or consume of its own, and is not
        /// used again.
        ring_buffer__free: {
            node: "LIBBPF_0.0.9",
            signature: unsafe extern "C" fn(rb: *mut abi::ring_buffer),
            fails: never, on: rb, moves_ownership: true, undoes: true,
            dispatches: none,
        },

        /// Waits up to `timeout_ms` milliseconds (0: not at all; -1: without limit) for the
        /// ring to have records, then calls the callback for each, inside this call. It
        /// answers how many it gave, or a negated code: `EINTR` where a signal ended the wait
        /// (read), or whatever the callback answered below 0, which stops the round with
        /// that record taken.
        ///
        /// # Safety
        ///
        /// `rb` is a live reader, polled by this thread alone. The callback is sound to run
        /// now.
        ring_buffer__poll: {
            node: "LIBBPF_0.0.9",
            signature: unsafe extern "C" fn(rb: *mut abi::ring_buffer, timeout_ms: c_int) -> c_int,
            fails: { code: negated_errno }, environmental: [EINTR],
            on: rb, moves_ownership: false, may_wait: true,
            dispatches: RingBuffer,
        },

        /// Calls the callback for each record the ring holds, inside this call, without
        /// waiting. It answers how many it gave, 0 for an empty ring, or what the callback
        /// answered below 0, which stops the round with that record taken; it has no failure
        /// of its own.
        ///
        /// # Safety
        ///
        /// `rb` is a live reader, polled by this thread alone. The callback is sound to run
        /// now.
        ring_buffer__consume: {
            node: "LIBBPF_0.0.9",
            signature: unsafe extern "C" fn(rb: *mut abi::ring_buffer) -> c_int,
            fails: { code: negated_errno },
            on: rb, moves_ownership: false, poll: { empty: 0 },
            dispatches: RingBuffer,
        },
    },
}
