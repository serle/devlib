//! Test-only declarations over the C fixture libraries `build.rs` builds from `tests/fixtures/c`
//! (feature `fixtures`, off by default and hidden from the surface), and over `libc.so.6`: each
//! exercises one variant of `library!`'s closed sets of keys. Several declarations share
//! one fixture library, so each test scenario has a binding of its own.

use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr::NonNull;

use worldports::{LibraryCall, Stateless, World, WorldExt};

use crate::decl::call::Ask;
use crate::decl::read::{dotted, major_minor, out_int, out_triple};
use crate::library;
use crate::{LoadError, Version};

/// What `FxMatch` matches the release against.
fn release_1_2_30() -> Result<Version, LoadError> {
    Ok(Version::release("1.2.30"))
}

/// What `FxMatchOther` matches the release against.
fn release_1_2_31() -> Result<Version, LoadError> {
    Ok(Version::release("1.2.31"))
}

pub mod getter;
pub mod lease;
mod sets;

pub use sets::{FxSet, FxSetAbsent, FxSetMissing, FxSetOptional, FxSetShort, FxSumPair};

library! {
    /// `libfxtick.so.1`: version 10200 through `int fxtick_version(int*)`, resolved by name.
    name: FxTick,
    sonames: ["libfxtick.so.1"],
    version: {
        function: "fxtick_version",
        read: out_int,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: minimum,
    resolve: dlsym,
}

library! {
    /// `libfxtick.so.1` again, for the union tests' rows.
    name: FxTickFloor,
    sonames: ["libfxtick.so.1"],
    version: {
        function: "fxtick_version",
        read: out_int,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: minimum,
    resolve: dlsym,
}

library! {
    /// `libfxtick.so.1` again, for the linker test's two consumer crates.
    name: FxUnion,
    sonames: ["libfxtick.so.1"],
    version: {
        function: "fxtick_version",
        read: out_int,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: minimum,
    resolve: dlsym,
}

library! {
    /// `libfxtick.so.1` read through `const char* fxtick_release(void)`, `"FXTICK 1.2.0030"`.
    name: FxRelease,
    sonames: ["libfxtick.so.1"],
    version: {
        function: "fxtick_release",
        read: dotted,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: minimum,
    resolve: dlsym,
}

library! {
    /// `libfxtick.so.1` read through `void fxtick_triple(int*, int*, int*)`, 1.2.3.
    name: FxTriple,
    sonames: ["libfxtick.so.1"],
    version: {
        function: "fxtick_triple",
        read: out_triple,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: minimum,
    resolve: dlsym,
}

library! {
    /// `libfxtick.so.1`'s release within the line 1.2.
    name: FxLine,
    sonames: ["libfxtick.so.1"],
    version: {
        function: "fxtick_release",
        read: dotted,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: { line: { major: 1, minor: 2 } },
    resolve: dlsym,
}

library! {
    /// `libfxtick.so.1`'s release against the line 1.3, which it is outside.
    name: FxLineOther,
    sonames: ["libfxtick.so.1"],
    version: {
        function: "fxtick_release",
        read: dotted,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: { line: { major: 1, minor: 3 } },
    resolve: dlsym,
}

library! {
    /// `libfxtick.so.1`'s release, matched against 1.2.30.
    name: FxMatch,
    sonames: ["libfxtick.so.1"],
    version: {
        function: "fxtick_release",
        read: dotted,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: { matches: release_1_2_30 },
    resolve: dlsym,
}

library! {
    /// `libfxtick.so.1`'s release, matched against 1.2.31, which it is not.
    name: FxMatchOther,
    sonames: ["libfxtick.so.1"],
    version: {
        function: "fxtick_release",
        read: dotted,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: { matches: release_1_2_31 },
    resolve: dlsym,
}

library! {
    /// `libfxtick.so.1`, reported only.
    name: FxReport,
    sonames: ["libfxtick.so.1"],
    version: {
        function: "fxtick_version",
        read: out_int,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: report,
}

library! {
    /// `libfxtick.so.1`, its version reported and never compared, and its symbols resolved (as
    /// `ef_vi`'s).
    name: FxReported,
    sonames: ["libfxtick.so.1"],
    version: {
        function: "fxtick_version",
        read: out_int,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: report,
    resolve: dlsym,
}

library! {
    /// `libfxtick.so.1`, reported only, through a version string its reader cannot read: found,
    /// at the unread version (as an OPAE or `ef_vi` whose reader reads nothing).
    name: FxReportUnread,
    sonames: ["libfxtick.so.1"],
    version: {
        function: "fxtick_garbled",
        read: dotted,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: report,
    resolve: dlsym,
}

library! {
    /// `libfxtick.so.1`, its version call one a test's world may refuse, for want of memory.
    name: FxWatched,
    sonames: ["libfxtick.so.1"],
    version: {
        function: "fxtick_version",
        read: out_int,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
        environmental: [ENOMEM],
    },
    compare: minimum,
    resolve: dlsym,
}

library! {
    /// `libfxold.so.1`: a library older than its version function, which is new in 2.0.
    name: FxOld,
    sonames: ["libfxold.so.1"],
    version: {
        function: "fxold_version",
        read: out_int,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: minimum,
    resolve: dlsym,
    requires: [{ capability: "fxold:version-call", required: { number: 20000 } }],
}

library! {
    /// `libfxtick.so.1` read through two functions together, `fxtick_major` and
    /// `fxtick_minor`: 1.6.
    name: FxMajorMinor,
    sonames: ["libfxtick.so.1"],
    version: {
        functions: ["fxtick_major", "fxtick_minor"],
        read: major_minor,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: minimum,
    resolve: dlsym,
}

library! {
    /// `libfxold.so.1`, whose major function has no minor beside it: unread, so its own row
    /// refuses it.
    name: FxMajorOnly,
    sonames: ["libfxold.so.1"],
    version: {
        functions: ["fxold_major", "fxold_minor"],
        read: major_minor,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: minimum,
    resolve: dlsym,
    requires: [{ capability: "fxold:version-pair", required: { release: "0.6" } }],
}

library! {
    /// `libfxnode.so.1`: nodes `FXNODE_1.1`, `1.9` and `1.12`, and the release 27 from its file
    /// name, `libfxnode.so.1.4.27.0`.
    name: FxNode,
    sonames: ["libfxnode.so.1"],
    version: {
        nodes: [
            { node: "FXNODE_1.1", witness: "fxnode_a" },
            { node: "FXNODE_1.9", witness: "fxnode_b" },
            { node: "FXNODE_1.12", witness: "fxnode_c" },
        ],
        release: { file_name_part: 2 },
    },
    compare: minimum,
    resolve: dlvsym,
}

library! {
    /// `libfxnode.so.1`, listing a node, `FXNODE_1.20`, the library does not define.
    name: FxNodeAhead,
    sonames: ["libfxnode.so.1"],
    version: {
        nodes: [
            { node: "FXNODE_1.1", witness: "fxnode_a" },
            { node: "FXNODE_1.9", witness: "fxnode_b" },
            { node: "FXNODE_1.12", witness: "fxnode_c" },
            { node: "FXNODE_1.20", witness: "fxnode_d" },
        ],
    },
    compare: minimum,
    resolve: dlvsym,
}

library! {
    /// `libfxnode.so.1`, listing only a node, `FXNODE_9.9`, the library does not define: no node
    /// is found, so the version is the unread one, and only release rows name the upgrade.
    name: FxNodeUnread,
    sonames: ["libfxnode.so.1"],
    version: {
        nodes: [{ node: "FXNODE_9.9", witness: "fxnode_a" }],
        release: { file_name_part: 2 },
    },
    compare: minimum,
    resolve: dlvsym,
}

library! {
    /// `libfxnode2.so.1`: the same nodes, under a file name with no release to read.
    name: FxNodeNoRelease,
    sonames: ["libfxnode2.so.1"],
    version: {
        nodes: [
            { node: "FXNODE_1.1", witness: "fxnode_a" },
            { node: "FXNODE_1.9", witness: "fxnode_b" },
            { node: "FXNODE_1.12", witness: "fxnode_c" },
        ],
        release: { file_name_part: 2 },
    },
    compare: minimum,
    resolve: dlvsym,
}

library! {
    /// `libfxgpa.so.1`: version 300, entries through a getter at a version, and per device
    /// through a device getter.
    name: FxGetter,
    sonames: ["libfxgpa.so.1"],
    version: {
        function: "fxgpa_version",
        read: out_int,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: minimum,
    resolve: {
        getter: "fxgpa_get",
        ask: FxGet,
        takes_version: true,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    resolve_per_device: {
        getter: "fxgpa_device_get",
        ask: FxDeviceGet,
        takes_version: false,
        on: device,
        moves_ownership: false,
        fails: never,
    },
}

/// How `int fxgpa_get(const char* name, void** out, int version)` is asked; `0` for found.
#[derive(Debug)]
pub enum FxGet {}

impl Ask for FxGet {
    type Handle = ();
    type Returned = c_int;

    unsafe fn ask<C, W>(
        w: &W,
        getter: NonNull<c_void>,
        _device: *mut c_void,
        name: &CStr,
        at: Version,
    ) -> Result<Option<NonNull<c_void>>, LoadError>
    where
        C: LibraryCall<Handle = (), Returned = c_int, Fails: Stateless>,
        W: World,
    {
        type Get = unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int) -> c_int;
        let Some(at) = at.as_number().and_then(|n| c_int::try_from(n).ok()) else {
            return Ok(None);
        };
        // SAFETY: the caller's contract: `getter` is the looked-up definition of `fxgpa_get`, of
        // this signature, as `Loader`'s `# Safety` promises of every address it answers.
        let getter = unsafe { core::mem::transmute::<NonNull<c_void>, Get>(getter) };
        let mut entry: *mut c_void = core::ptr::null_mut();
        let out = &raw mut entry;
        let status = w.call::<C>(()).run(
            // SAFETY: `name` is NUL-terminated; the getter writes one pointer to a live local.
            #[inline(always)]
            || unsafe { getter(name.as_ptr(), out, at) },
        );
        Ok(NonNull::new(entry).filter(|_| status == 0))
    }
}

/// How `void* fxgpa_device_get(void* device, const char* name)` is asked; the fixture's devices
/// are opaque tokens.
#[derive(Debug)]
pub enum FxDeviceGet {}

impl Ask for FxDeviceGet {
    type Handle = *mut c_void;
    type Returned = *mut c_void;

    unsafe fn ask<C, W>(
        w: &W,
        getter: NonNull<c_void>,
        device: *mut c_void,
        name: &CStr,
        _at: Version,
    ) -> Result<Option<NonNull<c_void>>, LoadError>
    where
        C: LibraryCall<Handle = *mut c_void, Returned = *mut c_void, Fails: Stateless>,
        W: World,
    {
        type Get = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;
        // SAFETY: the caller's contract: `getter` is the looked-up definition of
        // `fxgpa_device_get`, of this signature, as `Loader`'s `# Safety` promises of every
        // address it answers.
        let getter = unsafe { core::mem::transmute::<NonNull<c_void>, Get>(getter) };
        let entry = w.call::<C>(device).run(
            // SAFETY: `name` is NUL-terminated; the fixture only compares the device with null.
            #[inline(always)]
            || unsafe { getter(device, name.as_ptr()) },
        );
        Ok(NonNull::new(entry))
    }
}

library! {
    /// `libfxpair_a.so.1` and `libfxpair_b.so.1`, one library of two objects; the version, 100,
    /// in the first.
    name: FxPair,
    sonames: ["libfxpair_a.so.1", { soname: "libfxpair_b.so.1", witness: "fxpair_b" }],
    version: {
        function: "fxpair_version",
        read: out_int,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: minimum,
    resolve: dlsym,
}

library! {
    /// `libfxpair_a.so.1` (1.2.0) and `libfxpair_b.so.1` (1.3.1), within the line 1.2.
    ///
    /// Each soname's release is checked, as DOCA's four packages are, so the second, read
    /// through its own version function, is outside.
    name: FxPairLine,
    sonames: [
        "libfxpair_a.so.1",
        { soname: "libfxpair_b.so.1", witness: "fxpair_b", version: "fxpair_b_release" },
    ],
    version: {
        function: "fxpair_release",
        read: dotted,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: { line: { major: 1, minor: 2 } },
    resolve: dlsym,
}

library! {
    /// The same two objects within the line 1.3: the first soname, 1.2.0, is outside.
    name: FxPairLineAhead,
    sonames: [
        "libfxpair_a.so.1",
        { soname: "libfxpair_b.so.1", witness: "fxpair_b", version: "fxpair_b_release" },
    ],
    version: {
        function: "fxpair_release",
        read: dotted,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: { line: { major: 1, minor: 3 } },
    resolve: dlsym,
}

library! {
    /// `libfxpair_a.so.1` and a second soname no host has.
    name: FxPairBroken,
    sonames: ["libfxpair_a.so.1", { soname: "libfxabsent_b.so.1", witness: "fxabsent_b" }],
    version: {
        function: "fxpair_version",
        read: out_int,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: minimum,
    resolve: dlsym,
}

library! {
    /// `libfxdep.so.1`, whose version function, `fxdep_version`, only its dependency defines:
    /// the lookup through its handle answers another object's.
    name: FxDepVersion,
    sonames: ["libfxdep.so.1"],
    version: {
        function: "fxdep_version",
        read: out_int,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: minimum,
    resolve: dlsym,
}

library! {
    /// `libfxndep.so.1`: nodes `FXNDEP_1.0` (its own `fxndep_a`) and `FXNDEP_1.1`, whose
    /// witness, `fxndep_b`, only its dependency defines at that node.
    name: FxNodeDep,
    sonames: ["libfxndep.so.1"],
    version: {
        nodes: [
            { node: "FXNDEP_1.0", witness: "fxndep_a" },
            { node: "FXNDEP_1.1", witness: "fxndep_b" },
        ],
    },
    compare: minimum,
    resolve: dlvsym,
}

library! {
    /// A soname no host has.
    name: FxAbsent,
    sonames: ["libfxabsent.so.1"],
    version: {
        function: "fxabsent_version",
        read: out_int,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: minimum,
    resolve: dlsym,
}

library! {
    /// `libfxbroken.so.1`: there, but its dependency is not, so the loader refuses to open it.
    name: FxBroken,
    sonames: ["libfxbroken.so.1"],
    version: {
        function: "fxbroken_version",
        read: out_int,
        on: none,
        moves_ownership: false,
        fails: { code: returned },
    },
    compare: minimum,
    resolve: dlsym,
}

library! {
    /// glibc itself, `libc.so.6`: always in the process, read through `gnu_get_libc_version`.
    name: Glibc,
    sonames: ["libc.so.6"],
    version: {
        function: "gnu_get_libc_version",
        read: dotted,
        on: none,
        moves_ownership: false,
        fails: never,
    },
    compare: minimum,
    resolve: dlsym,
}

pub mod harness;
