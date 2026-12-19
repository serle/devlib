# Add a driver

How to teach `devlib` a library it does not know. This page is for a contributor: the new crate goes
into `devlib`'s own repository, not into yours.

## Why it lives here

A library is opened once, and checked once against the highest version anyone asked for. That works
only if the library has one declaration in the program. So the macro that writes one, `library!`, is
for the crates of this repository, and Cargo refuses a program with two crates that declare the same
library.

First ask whether it belongs. A library does if a vendor or a project ships it and a program loads
it. What the kernel itself offers (a system call, an ioctl, io_uring) belongs to `worldports`.
libbpf is a library; an `AF_XDP` socket is the kernel's.

## The declaration

It answers four questions. This is libbpf's, whole:

<!-- quoted from crates/devlib-bpf/src/library.rs -->
```rust,ignore
library! {
    /// libbpf, `libbpf.so.1`.
    name: Bpf,
    sonames: ["libbpf.so.1"],
    version: {
        functions: ["libbpf_major_version", "libbpf_minor_version"],
        read: major_minor,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: minimum,
    resolve: dlvsym,
    // `LIBBPF_1.2.0` came in release 1.2: a release floor covers a node.
    nodes: named_by_release,
    // ABI 1, the soname's
    requires: [{ capability: "bpf:abi", required: { release: "1.0" } }],
}
```

```text
 sonames  ─► which file is it?               open it, or find it in the process
 version  ─► how does it say its version?    call it, and read the answer
 compare  ─► which versions will do?         hold the version to the floor
 resolve  ─► how are its functions found?    look each one up
```

The other keys of `version` describe the call `devlib` makes: on no object, creating and ending
nothing, with no way to fail. A test's world is told of that call like any other.

Read the library's header and its exported symbols (`objdump -T`), and choose:

| what you find | write |
|---|---|
| one shared object | one soname, with its number: `libfoo.so.1`, never `libfoo.so` |
| several that make one library | each soname; after the first, a `witness`: a symbol only that one has |
| **the version:** `int f(int*)` | `function: "f", read: out_int` |
| `const char* f(void)`, such as `"DPDK 25.11.3"` | `function: "f", read: dotted` |
| `void f(int*, int*, int*)` | `function: "f", read: out_triple` |
| two functions, major and minor | `functions: ["f", "g"], read: major_minor` |
| another signature | `function: "f"`, with a reader of your own |
| no version function, but labels on the symbols | `nodes: […]`, oldest first, each with a witness |
| **which will do:** any from the floor up | `compare: minimum` |
| one release line only | `compare: { line: { major: 3, minor: 6 } }` |
| a driver that checks for itself | `compare: report` |
| **the functions:** plain names | `resolve: dlsym` |
| labelled symbols | `resolve: dlvsym` |
| a function that hands out functions | `resolve: { getter: "…", … }` |

`requires` holds the declaration's own rows. libbpf has one because a copy linked into the program
has no soname to say its interface is version 1. The other reason is a version function newer than
the library itself: Vulkan's appeared in 1.1, so a loader without it is too old, and the row makes
the refusal say so.

A library that fits none of these needs a new choice in the core. Open an issue first: the choice
must name no library, and have a test of its own.

## The crate

With `foo` for the library, beside the others in `crates/`:

| file | what it holds |
|---|---|
| `crates/devlib-foo/Cargo.toml` | `links = "devlib-libfoo.so.1"`; the dependencies are `devlib` and `worldports` |
| `build.rs` | a `main` that does nothing, which `links` asks for |
| `src/library.rs` | the declaration, and `status(&w)` |
| `src/lib.rs` | the crate's documentation, with one program |
| `README.md` | what it is, one program, and what is not yet checked |
| `tests/host.rs` | opens the real library, or says it was skipped |
| `tests/world.rs` | opens a stand-in of Rust functions, as [the last page](https://github.com/serle/devlib/blob/main/docs/guide/04-test-without-hardware.md) does |

Add it to the workspace, to the tables of the README, to `tests/docs`, and to the lists in the core's `tests/report.rs` and
`tests/examples.rs`. `crates/devlib-xrt` is the smallest to copy from; `crates/devlib-bpf` is a
complete one.

A declaration that contradicts itself does not build: a second soname without a witness, labels out
of order, a row of the wrong shape.

## Listing the functions

A crate can stop at the declaration, and its users write signatures themselves. The next step is a
`catalogue!`, which lists them once so that a table can say `_`. A row gives a function its
signature, how it fails, which failures a test may ask for, and whether it creates or ends
something:

<!-- quoted from crates/devlib-nvml/src/catalogue.rs -->
```rust,ignore
/// How much of the device's BAR1 there is, is free and is used, in bytes.
nvmlDeviceGetBAR1MemoryInfo: {
    signature: unsafe extern "C" fn(
        device: abi::nvmlDevice_t, bar1Memory: *mut abi::nvmlBAR1Memory_t,
    ) -> abi::nvmlReturn_t,
    fails: { code: returned }, environmental: [NOT_SUPPORTED, GPU_IS_LOST],
    misuse: [UNINITIALIZED, INVALID_ARGUMENT], on: device, moves_ownership: false,
    refused_writes: nothing,
},
```

The C types go in `abi`, and `devlib`'s `test_util` compares both with the installed header:
`tests/abi.rs` for sizes and offsets, `tests/prototypes.rs` for signatures. Last come the types that
own what the library makes, and free it when dropped.

Say plainly in the README what has run. A crate whose library has never been opened for real is
**unproven**, and says so in its first line.

## Before you send it

```text
cargo test -p devlib-foo
cargo test -p docs
scripts/checks.sh
```

The last runs every check there is, and expects the proven libraries to be installed. The full
meaning of each key is in the documentation of the macros, `devlib::library` and `devlib::catalogue`
(`cargo doc -p devlib --open`).
