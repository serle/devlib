# devlib-bpf

libbpf, `libbpf.so.1`, the library that loads small programs into the Linux kernel: its functions,
its C types, and Rust owners for loaded objects, attached programs, maps and ring buffers.

One of the crates of [`devlib`](https://github.com/serle/devlib), which opens a device's library while
the program runs, so that one binary works on a machine with the device and on one without.

An `AF_XDP` socket, through which a program receives frames past the kernel's network stack, is the
kernel's own, so `worldports` makes it. This crate loads and attaches the program that steers frames
to it, and puts the socket in the program's map.

## What it holds

- `Bpf`: the library. Its release is read through `libbpf_major_version` and
  `libbpf_minor_version` together, and held to devlib's own row, `bpf:abi` at 1.0, the soname's
  ABI. `status(&w)` is its line of a status report.
- 24 catalogued functions, each with its signature, the node its symbol is exported at, the
  failures it answers and which of them a test may ask for.
- `abi`: the C types those signatures name, laid out as the headers of libbpf 1.6 have them.
  `codes`: the host's error numbers and libbpf's own fourteen.
- `ShareXdpSockets`: the bound that code generic over a world names to put the world's own
  `AF_XDP` socket in a map.
- Owners: `Object` (a loaded object, closed when dropped), `Program`, `Map` and `XskMap`
  (borrowed from it), `Link` (a program attached to an interface, detached when dropped) and
  `RingBuffer` (a reader of a ring-buffer map, which hands each record to a handler inside the
  poll). `attached` reads what an interface has attached and what its driver can do.

The crate documentation has a worked example: load, attach, steer to a socket, read a map,
read a ring buffer.

The crate depends on the core, on `worldports` and on `thiserror`: naming it brings in no
other family.

## What is checked, and against what

- Every type's layout and every constant against the installed headers, by a C probe; every
  signature against the header's prototype, by the C compiler; every symbol's node against the
  installed library.
- Every failure a test may ask for, refused in turn: the answer is the one the row documents,
  and libbpf is never called.
- The end-to-end path on a veth pair: an object loaded with no warning from libbpf, a program
  the verifier refuses and its reasons, a program attached, frames steered to an `AF_XDP`
  socket of `worldports`' making, a map read, a ring buffer read by a handler, everything
  detached. This needs the right to load programs, so it runs where `DEVLIB_XDP_IF` and
  `DEVLIB_XDP_PEER` name the two ends of a link nothing else uses, and says it is skipped
  elsewhere.
- Where libbpf calls the program's callbacks, against libbpf's source, where that is installed.

## What is not yet checked

- A real network card. Everything above ran on a veth pair; an attach to a physical port, its
  time, and zero-copy sockets have not run through this crate's owners.
- A libbpf other than 1.6 on x86-64 Linux.
- The printer, `libbpf_set_print`, has its row and no owner: a program sets it through the row.

## The test fixtures

`tests/fixtures/` holds three small BPF objects and their sources. Two are plain `no_std` Rust
(`programs/`), built by a pinned nightly with the toolchain's own LLVM tools and no other
linker; one is C, built by clang, as a cross-check. `tests/fixtures/build.sh` rebuilds them,
and with `--check` compares the result with the committed bytes. The tests load the committed
objects, so they need neither the nightly nor clang.

## Platform

x86-64 Linux, kernel 7.0 or later. Building for another target is a compile error.

## Notice

The C types in `src/abi/` are transcribed from libbpf's `bpf/libbpf.h`, taken under the
BSD 2-Clause licence: see `NOTICE` and `LICENSES/BSD-2-Clause.txt`. Everything else is
licensed as the workspace is: MIT or Apache-2.0, at your option.
