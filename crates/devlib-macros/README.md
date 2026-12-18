# devlib-macros

The macros of [`devlib`](https://github.com/serle/devlib). You do not depend on this crate: `devlib` exports each of them, at the
same version.

| macro | who writes it |
|---|---|
| `#[devlib::table]` | anyone who calls a device library |
| `devlib::library!` | the author of a library's crate: how the library is found, checked and searched |
| `devlib::catalogue!` | the same author: the library's functions, so that a table can say `_` |
| `devlib::abi!` | the same author: its C types, so that a test can compare them with the header |

The first is the one most programs need:

```rust
use devlib::Version;
use worldports_host::Host;

#[devlib::table(library = devlib_cuda::Cuda, requires("pricing" = Version::number(12020)))]
struct Gpu {
    /// A function `devlib-cuda` lists: its signature is known.
    cuInit: _,
    /// One newer than the version required: absent from an older driver.
    cuGreenCtxCreate: Option<_>,
}

fn main() {
    if let Ok(gpu) = Gpu::resolve(&Host) {
        // SAFETY: `cuInit` takes 0.
        println!("{:?}", unsafe { gpu.cuInit(0) });
    }
}
```

A mistake in a table is reported at the word that makes it, and all of them at once: a key that does
not exist, a version of the wrong shape, a function newer than the version required.

The other three are for `devlib`'s own crates; [add a
driver](https://github.com/serle/devlib/blob/main/docs/guide/05-add-a-driver.md) shows them at work.

MIT or Apache-2.0, at your option.
