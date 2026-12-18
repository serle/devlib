# Errors and refusals

What can be missing, how a program hears of it, and what to tell the person who runs it.

## Two kinds of failure

- **The library cannot be used.** `devlib` answers a `LoadError` before any of your calls. It is
  the same for every library, and this page is about it.
- **A call failed.** The library answered a code of its own: a `CUresult`, an `errno`. The
  library's crate names those codes, and the types that own things (a context, a registration) put
  them in their errors with the name of the call.

`devlib` never hides a refusal behind a fallback. It says what it found, and your program decides.

## Say what to do

A `LoadError` has the facts an operator needs, and prints as one line. Where you know your users,
turn it into advice:

```rust
use devlib::LoadError;
use worldports_host::Host;

fn advice(why: LoadError) -> String {
    match why {
        LoadError::NotOffered { library, symbol: None } => {
            format!("{library} is not on this machine: install it, or run without the device")
        }
        LoadError::NotOffered { library, symbol: Some(symbol) } => {
            format!("{library} lacks {symbol}: reinstall it")
        }
        LoadError::DriverTooOld { library, found, required, consumer, .. } => {
            format!("{library} is {found}, and {consumer} needs {required}: upgrade it")
        }
        LoadError::Mismatch { library, symbol: Some(symbol), .. } => {
            format!("{library}: {symbol} is in the wrong place: keep one copy of the library")
        }
        LoadError::Mismatch { library, found, expected, symbol: None } => {
            format!("{library} is {found}, and this program needs {expected}")
        }
        // a failed version call, or a library another thread is opening; the type may grow
        other => other.to_string(),
    }
}

fn main() {
    match devlib_doca::Doca::open(&Host) {
        Ok(doca) => println!("DOCA {}", doca.version()),
        Err(why) => println!("{}", advice(why)),
    }
}
```

On a machine without DOCA:

```text
Doca is not on this machine: install it, or run without the device
```

`open`, used here, opens the library with no table, for a program that only asks what is there.

| refusal | how it comes about |
|---|---|
| `NotOffered`, no symbol | the package is not installed, or the loader cannot find it |
| `NotOffered`, with a symbol | part of an installation, or a build with features left out |
| `DriverTooOld` | the machine's driver is behind what the program was written for |
| `Mismatch`, with a symbol | an `LD_PRELOAD`, a second copy, or a copy linked in without the names it needs |
| `Mismatch`, no symbol | a library that works only within one release line, as DOCA 3.6 does |
| `CallFailed` | the library answered an error when asked its version or a function |
| `NotYet` | another thread is opening it; the only answer that is not kept, so ask again |
| `OtherLoader` | two simulated machines share one cache: a mistake in a test's set-up |

A refusal is kept like a success: a driver installed while the program runs is seen by the next
run.

## In a library crate

Keep the refusal whole beside the library's own codes, and let the program choose the words:

```rust
use devlib::LoadError;
use devlib_cuda::CallError;

#[derive(Debug)]
pub enum PricingError {
    /// The driver cannot be used: price on the CPU.
    NoGpu(LoadError),
    /// The driver refused a call.
    Gpu(CallError),
}

impl From<LoadError> for PricingError {
    fn from(why: LoadError) -> Self {
        Self::NoGpu(why)
    }
}

impl From<CallError> for PricingError {
    fn from(why: CallError) -> Self {
        Self::Gpu(why)
    }
}
```

## Two crates, two versions

Your program may link two crates that both call CUDA, one written for 12.2 and one for 12.4. The
process has one driver, so there is one check. The rows of every crate in the binary are gathered
when it is linked, and the highest is the floor for all:

```text
 crate pricing   requires 12020 ─┐
                                 ├─► floor 12040, set by hedging ─► one check of one driver
 crate hedging   requires 12040 ─┘
```

On a 12.2 driver both crates are refused, though `pricing` alone would have run, and the error
names `hedging`. A crate that works without its newer function says so with `Option<_>` and a
lower row.

## A report for the operator

`devlib::report` checks a list of libraries and prints a block for each. A program can offer it as
a command to run before a deployment:

```rust
use devlib::Version;
use devlib_cuda::Cuda;
use devlib_doca::Doca;
use devlib_dpdk::Dpdk;
use devlib_ibverbs::Ibverbs;
use worldports_host::Host;

/// What this program runs on.
type Needs = (Cuda, Ibverbs, Dpdk, Doca);

#[devlib::table(library = devlib_cuda::Cuda, requires("pricing" = Version::number(12020)))]
struct Gpu {
    cuInit: _,
}

#[devlib::table(library = devlib_ibverbs::Ibverbs, requires("gpu-memory" = Version::node("IBVERBS_1.12")))]
struct Card {
    ibv_reg_dmabuf_mr: _,
}

fn main() {
    let _ = (Gpu::resolve(&Host), Card::resolve(&Host));
    for library in devlib::report::<Needs>(&Host) {
        println!("{library}");
    }
    println!("{}", devlib::Device::rdma("mlx5_0").status::<Dpdk>(&Host));
}
```

```text
libcuda.so.1      found 13000 (opened)   floor 12020   ok
  pricer    pricing                12020   ◄ sets the floor
  resolved: pricer
libdoca_common.so  absent   not offered
libibverbs.so.1   found IBVERBS_1.13, release 61 (opened)   floor IBVERBS_1.12   ok
  pricer    gpu-memory             IBVERBS_1.12 ◄ sets the floor
  resolved: pricer
librte_eal.so.26  found 25.11.3 (opened)   floor 25.11.0   ok
  devlib    dpdk:abi               25.11.0 ◄ sets the floor
mlx5_0 firmware  found 26.38.1002   floor 26.27.0090 (ConnectX-6 Lx)   ok
```

From a crate called `pricer`, with a ConnectX-6 Lx in the machine and no DOCA (the card's own name was
in place of `mlx5_0`). Under each library are the rows of every crate in the program, and the one that sets the floor.
`opened` means `devlib` opened the library; `in process`, that it was there already. A row named
`devlib` is the library's crate's own.

The last line is a card's **firmware**, the program inside the card, which some drivers need at a
minimum version of its own. Here it is checked against what DPDK asks of that card. `Device` comes
with `devlib`'s feature `firmware`.

Each line also has its verdict as a value, `outcome()`, for a program that stops on the first
library it cannot do without. The report covers the libraries you list: one that a dependency uses,
and you leave out, has no line.

Next: [share memory between devices](https://github.com/serle/devlib/blob/main/docs/guide/03-share-memory.md).
