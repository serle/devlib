# devlib-efvi

Solarflare's `ef_vi`, `libciul.so.1`, the library that drives its network cards from a program: opened
and its version read.

**Unproven.** No part of this crate has run against a real copy of `ef_vi`. It opens the library and
lists none of its functions.

One of the crates of [`devlib`](https://github.com/serle/devlib), which opens a device's library while
the program runs, so that one binary works on a machine with the device and on one without.

## What it holds

- `Efvi`: the library. Its driver-interface digest is read through `ef_vi_driver_interface_str`
  and printed in the status report; it is compared with nothing, because the char driver checks
  the interface itself at the first allocation. Tables resolve by name.
- `status(&w)`: the library's line of a status report.

The crate depends on the core and on `worldports`, and on nothing else: naming it brings in no
other family.

## What is not yet checked

The declaration has not run on a real copy of the library. Its tests run it against a table of
Rust functions that stands for the library, and on a machine that has the library they bind it
and print its line.

- The version function's name, signature and meaning are taken from the library's documentation
  and headers; no real copy has confirmed them.
- No function of the library is catalogued. A consumer's table writes each signature itself, and
  nothing compares it with the library's headers.
- No C type of the library is declared, so there is no layout to check against the headers.
- No call is counted, labelled or refused by entry: an observer is told the library's own calls
  while it binds, and nothing else.
- No failure code is listed, and no owner type holds anything the library makes.

## Platform

x86-64 Linux, kernel 7.0 or later. Building for another target is a compile error.

## Notice

Nothing here is transcribed from the library's headers, so the crate carries no notice of
another licence. It is licensed as the workspace is: MIT or Apache-2.0, at your option.
