//! `devlib-macros`: the `#[devlib::table]` attribute, re-exported as `devlib::table`,
//! and `library!`, which a family's crate declares its library with.
//!
//! The attribute parses its keys and its struct and spans its own errors at the token they
//! concern: an unknown, repeated or missing key, a struct that is not one of named entries, a
//! derive the attribute writes itself, an entry key it does not know. All of them are reported
//! at once. The checks that need a library's own values (its shape, its node list, its line, its
//! resolution, all defined in `devlib`) are `const`-evaluated in the expansion, each spanned at
//! the row, entry or key it checks.

mod abi;
mod catalogue;
mod library;
mod table;
mod table_catalogued;
mod value;

use proc_macro::TokenStream;

/// Errors gathered while parsing, reported together.
#[derive(Default)]
struct Errors(Option<syn::Error>);

impl Errors {
    fn push(&mut self, e: syn::Error) {
        match &mut self.0 {
            Some(all) => all.combine(e),
            None => self.0 = Some(e),
        }
    }

    /// Keeps `result`'s error and answers its value, if it has one.
    fn keep<T>(&mut self, result: syn::Result<T>) -> Option<T> {
        result.map_err(|e| self.push(e)).ok()
    }

    fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    fn finish(self) -> syn::Result<()> {
        self.0.map_or(Ok(()), Err)
    }
}

/// Declares a consumer's table over a devlib library: its rows and its entries.
///
/// ```text
/// #[devlib::table(library = devlib_cuda::Cuda, requires("cuda:managed-location" = Version::number(12020)))]
/// pub(crate) struct Driver {
///     cuMemHostRegister: unsafe extern "C" fn(*mut c_void, usize, c_uint) -> CUresult,
/// }
/// ```
///
/// Keys: `library` (required), `requires(…)` (the table's rows, none by default) and
/// `per_handle(handle = <type>)`. Each field is an entry named as its C symbol, typed
/// `unsafe extern "C" fn(..)`, with `#[devlib(node = "…")]` on a library that resolves by node,
/// and `#[devlib(since = Version::number(12020))]`, the version the entry appeared in, on a
/// library whose getter takes a version: the getter is asked for each entry at its own.
///
/// Over a library that has a catalogue, a field is written `name: _` or `name: Option<_>` and
/// takes its type, node and version from the catalogue; `resolve(&w)` then answers the
/// family's bound table, whose methods are the calls. Such a table holds bare only what its
/// floor covers. With `per_handle(handle = <type>)` it is a table read from a handle the
/// library returned: it holds that handle's slots (and may hold entries found once for the
/// process), has no `resolve`, and is read with the bound table's `resolve_for(handle)`:
///
/// ```text
/// #[devlib::table(library = devlib_ibverbs::Ibverbs, per_handle(handle = *mut abi::ibv_context))]
/// struct Ops {
///     post_send: _,
///     poll_cq: _,
///     query_port_ex: Option<_>,
/// }
///
/// let ops = unsafe { verbs.resolve_for::<Ops>(context) }?;
/// let rc = unsafe { ops.post_send(qp, &raw mut wr, &raw mut bad) };
/// ```
#[proc_macro_attribute]
pub fn table(args: TokenStream, item: TokenStream) -> TokenStream {
    match table::expand(args.into(), item.into()) {
        Ok(tokens) => tokens.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

/// Declares one library devlib binds, from a `key: value` block: its sonames, how its version
/// is read and compared, how its entries resolve, and devlib's own rows.
///
/// ```text
/// library! {
///     /// The CUDA driver API, `libcuda.so.1`.
///     name: Cuda,
///     sonames: ["libcuda.so.1"],
///     version: { function: "cuDriverGetVersion", read: out_int,
///                on: none, moves_ownership: false, fails: { code: returned } },
///     compare: minimum,
///     resolve: { getter: "cuGetProcAddress_v2", ask: ProcAddress, takes_version: true,
///                on: none, moves_ownership: false, fails: { code: returned } },
/// }
/// ```
///
/// The keys, in this order:
///
/// | key | | value |
/// |---|---|---|
/// | `name` | required | the library's type, one word; the `///` lines before it document the type |
/// | `family` | optional | a string, the library's name in its calls' entries; by default `name` in lower case |
/// | `sonames` | required | a list, each a string or `{ soname: "…", witness: "…", version: "…" }`, the last two optional |
/// | `needs` | optional | a list, each a soname or `{ soname: "…", optional: true }`: the files the library's own files use and do not record. With `sonames` they are one set, opened in one call; an optional one is left out where it is installed nowhere. The loader looks for a set's files in its cache and `LD_LIBRARY_PATH`, and not through the program's `RUNPATH`, which serves only a file opened alone |
/// | `version` | required | `{ function: "…", read: <reader>, <call> }`, `{ functions: ["…", "…"], read: <pair reader>, <call> }`, or `{ nodes: [{ node: "…", witness: "…" }, …], release: { file_name_part: n } }`, `release` optional; or `{ pinned: "26.01" }`, the release the sonames belong to, for a library that says its version nowhere (`compare` is then `report`, and the first soname names a `witness`) |
/// | `compare` | required | `minimum`, `report`, `{ line: { major: n, minor: n } }` or `{ matches: <function> }` |
/// | `resolve` | optional | `dlsym`, `dlvsym`, or `{ getter: "…", ask: <asker>, takes_version: <bool>, <call> }`; without it the library is report-only |
/// | `resolve_per_device` | optional | a getter's row, with `on: device` |
/// | `requires` | optional | a list of `{ capability: "…", required: { release: "…" } }`, or `{ number: n }`, or `{ node: "…" }` |
///
/// `<call>` is the facts of a function devlib calls itself: `on: none` (`device` for a per-device
/// getter), `moves_ownership: false`, `fails: never` or `fails: { code: returned }`, and
/// optionally `environmental: [ENOMEM, …]` (none by default) and `may_wait: <bool>` (false by
/// default). A reader, a pair reader and an asker are types in scope that implement devlib's
/// `Reader`, `PairReader` and `Ask`.
///
/// Beside the type named by `name`, the expansion writes a hidden module `<family>_calls` with
/// one entry type per function devlib calls, named as the C function
/// (`cuda_calls::cuDriverGetVersion`, the entry `cuda.cuDriverGetVersion`), and each call is made
/// through the world. The expansion names the core as `::devlib`: a family's crate depends on
/// `devlib` under that name.
#[proc_macro]
pub fn library(input: TokenStream) -> TokenStream {
    match library::expand(input.into()) {
        Ok(tokens) => tokens.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

/// Declares a family's entries: one row per C function a consumer or a test binds, under the
/// family's one `library!` type.
///
/// ```text
/// devlib::catalogue! {
///     // SAFETY: every signature, type and node is libibverbs', from the source its row names.
///     unsafe library: Ibverbs,
///     file: "libibverbs.so.1",
///     functions: {
///         /// Allocates a protection domain on `context`.
///         ibv_alloc_pd: {
///             node: "IBVERBS_1.1",
///             signature: unsafe extern "C" fn(context: *mut abi::ibv_context) -> *mut abi::ibv_pd,
///             fails: { sentinel: NULL, code: errno },
///             environmental: [ENOMEM],
///             on: context,
///             moves_ownership: true,
///             refused_writes: nothing,
///         },
///     },
/// }
/// ```
///
/// The block's keys: `unsafe library` (the `library!` type, one word in scope; the keyword is
/// the author's word for every signature), `file` (the soname the functions are in), `family`
/// (optional; by default the library's name in lower case, as `library!`'s), `codes` (optional;
/// the module whose `NonZeroI32` constants the rows' failure names are, `devlib::errno` by
/// default), `code_lists`, `thread_locals`, `globals`, `dispatchers`, `functions`, `slots` and
/// `calls`.
///
/// `slots:` lists the function pointers the library keeps in a structure it returned, which a
/// C program calls through a header's inline function. It is a list of groups, one per table
/// of such pointers:
///
/// ```text
/// slots: [
///     {
///         handle: *mut abi::ibv_context,      // what the table is read from, as C passes it
///         table: abi::ibv_context_ops,        // the table's type, among the family's C types
///         read: crate::slots::ops,            // the family's function from a handle to where its table starts
///         entries: {
///             /// Posts a chain of send requests to a queue pair.
///             post_send: {
///                 signature: unsafe extern "C" fn(
///                     qp: *mut abi::ibv_qp, wr: *mut abi::ibv_send_wr,
///                     bad_wr: *mut *mut abi::ibv_send_wr,
///                 ) -> c_int,
///                 fails: { code: returned }, environmental: [ENOMEM],
///                 on: qp, moves_ownership: true, refused_writes: { bad_wr: wr },
///             },
///         },
///     },
/// ],
/// ```
///
/// An entry of a group is a row as a function's is, less `node`, `since`, `optional` and
/// `from`: no name finds a slot, and whether a table needs it is the table's `_` or
/// `Option<_>`. Its `c_name` is the field that holds it, where that is not the row's name. The
/// field's type is `Option<the row's signature>`, and `read` is
/// `unsafe fn(handle, offset: usize) -> Option<NonNull<table>>`: where the table is for this
/// handle, or `None` where the handle has none that reaches the field at `offset`. A slot is a
/// world call like any row: told, counted, and refused under the same `fails:` forms. It sits
/// only in a table marked `per_handle(handle = ..)` (see `#[devlib::table]`), read once per
/// handle with the bound table's `resolve_for(handle)`.
///
/// A row's keys:
///
/// | key | | value |
/// |---|---|---|
/// | `signature` | required | `unsafe extern "C" fn(name: type, ..) -> type`, every argument named |
/// | `fails` | required | `never`, `{ code: returned }`, `{ code: returned, except: [..] }`, `{ code: negated_errno }`, `{ code: negated_errno, except: [..] }` (the codes listed are news such as "call again", told to the world as answers), `{ sentinel: -1, code: negated_errno }` (a negated code, or a bare -1 with no reason, which is the failure `FAILED`), `{ sentinel: NULL, code: errno }`, `{ sentinel: -1, code: errno }`, `{ sentinel: -1 \| NULL, code: { library: <thread-local> } }`, `{ below: 0, code: { library: <thread-local> } }`, `{ sentinel: <value>, code: none }`, `{ count: 0 }` or `{ convention: <path> }` |
/// | `on` | required | the one argument the call is made on, the thing whose lifetime the call belongs to (a queue's call is on its port, the queue an ordinary argument), or `none` |
/// | `moves_ownership` | required | whether the call creates, hands over or destroys something |
/// | `node` | a library that versions its symbols | the symbol's default version node, or `unversioned` |
/// | `c_name` | optional | the name the library is asked for, where it is not the row's |
/// | `since` | a getter that takes a version | the version the entry appeared in |
/// | `optional` | optional | `true`: the library may lack it at any version |
/// | `from` | optional | the soname that exports it, where it is not `file` |
/// | `environmental`, `observed` | optional | the failures a test may ask for, by name |
/// | `misuse`, `async_error`, `sources` | optional | recorded; no test asks for them. `misuse` may name `FAILED`, in any form: the answer with no reason is then the caller's doing (a bare -1 for a buffer the card may not read). A `{ sentinel: -1, code: negated_errno }` row lists `EPERM` in no list, this one included: `-EPERM` is the bare -1 |
/// | `undoes` | a row that frees, closes, stops or removes | `true`: the call must run, so the row may list no `environmental` code |
/// | `refused_writes` | a refusable row with a `*mut` argument | `{ <out argument>: <argument or zero> }`, or `nothing` |
/// | `may_wait` | optional | `true`, or `{ fd: ".." }` |
/// | `calls_back` | a row that hands the library a function | `{ with: <the argument that is the function, or argument.field>, context: <the argument the library hands back to it>, times: once \| many, runs_in: call \| <a dispatcher> \| library_thread }`. A callback that runs once, later, needs `lends` |
/// | `lends` | a row that lends memory past its return | `{ memory: [<arguments>], until: calls_back, refused: handed_back \| kept }`; for a library with no callback, `context: <argument.field>` and `until: { row: <the row that hands the context back>, in: <argument.field> }` |
/// | `dispatches` | every row made on a dispatcher's handle | a dispatcher, a list of them, or `none`: whose callbacks the library may run during this call |
///
/// `dispatchers:` lists the owners whose callbacks the library runs, or whose leases a row
/// starts:
///
/// ```text
/// dispatchers: {
///     QueuePair: { handle: abi::spdk_nvme_qpair, delivery: inline, thread: caller,
///                  at_destroy: runs, inside: [spdk_nvme_ns_cmd_read] },
/// },
/// ```
///
/// `handle` is the C type a row is made on when it is this owner's (or a list of them);
/// `delivery` the library's own shape, `inline` (it calls a function on the caller's thread),
/// `polled` (it hands the context back as data) or `concurrent` (it calls a function on a
/// thread of its own, `thread: library`); `at_destroy` what it does with what is still out when
/// the owner ends, `runs` (each callback, inside the destroy), `never` or `later`; `inside` the
/// rows legal inside one of its callbacks, each of which `dispatches` it. The macro refuses a
/// row on a dispatcher's handle with no `dispatches`, a `runs_in` no row dispatches, a callback
/// on a polled owner, and every name that is no argument, row or dispatcher. It records the
/// keys in `PROTOTYPES` and the section in `<Family>::DISPATCHERS`.
///
/// It writes, per row, an empty enum named as the C function with its `worldports::LibraryCall`
/// and `devlib::Catalogued` impls; and once, `Bound` (a table with its world), its views
/// `Labelled` and `Always`, and a method per row on each, which makes the call through the
/// world. A `#[devlib::table]` whose fields are written `name: _` or `name: Option<_>` holds
/// these entries, and its `resolve(&w)` answers a `Bound`.
#[proc_macro]
pub fn catalogue(input: TokenStream) -> TokenStream {
    match catalogue::expand(input.into()) {
        Ok(tokens) => tokens.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

/// Declares a family's C types: ordinary Rust items, each saying what it is in C.
///
/// ```text
/// devlib::abi! {
///     #[abi(c = "struct ibv_pd")]
///     #[repr(C)]
///     pub struct ibv_pd { pub context: *mut ibv_context, pub handle: u32 }
///
///     /// A type the program only holds pointers to.
///     #[abi(c = "struct ibv_context", opaque)]
///     pub struct ibv_context;
///
///     #[abi(c = "enum ibv_access_flags", flags, prefix = "IBV_ACCESS_")]
///     #[repr(transparent)]
///     pub struct ibv_access_flags(pub c_uint);
///     impl ibv_access_flags {
///         pub const LOCAL_WRITE: Self = Self(1);
///     }
/// }
/// ```
///
/// `#[abi(..)]` takes `c = ".."` (required: the type's kind and tag in C), `opaque` (an
/// incomplete C type, written `pub struct name;`), `flags` (an integer newtype whose values are
/// or-ed together: the macro writes the operators, `empty`, `bits`, `union` and `contains`) and
/// `prefix = ".."` (what C puts before each constant's name). On a constant, `c = ".."` is its
/// whole C name where the prefix does not give it.
///
/// On a field it takes `bits` (the field stands for a run of C bit fields) and `padding` (C
/// has no such member), each of which leaves the field out of the comparison with the header,
/// and `anonymous` (the field stands for a C union that has no name, and is named for one of
/// that union's members: its offset is compared, its width is not). Every other field's offset
/// and width are compared with the header's.
///
/// A `pub type` in the block is a function type the header declares by the same name, a
/// callback: `pub type acme_done = unsafe extern "C" fn(ctx: *mut c_void);`, bare or in an
/// `Option`. It is recorded in the block's `CALLBACKS`, and a family's prototypes test compares
/// each with the header's `typedef`. Any other alias goes outside the block.
///
/// The macro writes `Clone`, `Copy` and an all-zero `Default` for every type with a layout,
/// `Debug` for a newtype, whose `PartialEq` and `Eq` it derives (so a constant is a pattern), a `#[doc(alias)]` of its C name on each
/// constant, and `TYPES`, one `devlib::abi::Type` per type.
#[proc_macro]
pub fn abi(input: TokenStream) -> TokenStream {
    match abi::expand(input.into()) {
        Ok(tokens) => tokens.into(),
        Err(e) => e.to_compile_error().into(),
    }
}
