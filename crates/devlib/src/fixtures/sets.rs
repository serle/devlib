//! Test-only declarations over the fixture libraries that load only as one set
//! (`libfxset_*.so.1`), each with a pinned version: a set that opens, one with an optional
//! member that is not installed, one with a required member that is not, one that is a file
//! short, one whose own file is not installed, and a library that declares a file the set
//! only needs.

use crate::library;

library! {
    /// `libfxset_env.so.1` and `libfxset_nvme.so.1`, which use each other and
    /// `libfxset_sum.so.1`.
    name: FxSet,
    sonames: [
        { soname: "libfxset_env.so.1", witness: "fxset_env_init" },
        { soname: "libfxset_nvme.so.1", witness: "fxset_connect" },
    ],
    needs: ["libfxset_sum.so.1"],
    version: { pinned: "4.2" },
    compare: report,
    resolve: dlsym,
}

library! {
    /// The same set with an optional member that is installed nowhere: it opens without it.
    name: FxSetOptional,
    sonames: [
        { soname: "libfxset_env.so.1", witness: "fxset_env_init" },
        { soname: "libfxset_nvme.so.1", witness: "fxset_connect" },
    ],
    needs: [{ soname: "libfxset_gone.so.1", optional: true }, "libfxset_sum.so.1"],
    version: { pinned: "4.2" },
    compare: report,
    resolve: dlsym,
}

library! {
    /// The same set with a required member that is installed nowhere.
    name: FxSetMissing,
    sonames: [
        { soname: "libfxset_env.so.1", witness: "fxset_env_init" },
        { soname: "libfxset_nvme.so.1", witness: "fxset_connect" },
    ],
    needs: ["libfxset_sum.so.1", "libfxset_gone.so.1"],
    version: { pinned: "4.2" },
    compare: report,
    resolve: dlsym,
}

library! {
    /// `libfxset_short.so.1`, whose one use is of the optional member that is installed
    /// nowhere: the set is tried again without it, and is then a file short.
    name: FxSetShort,
    sonames: [{ soname: "libfxset_short.so.1", witness: "fxset_short" }],
    needs: ["libfxset_sum.so.1", { soname: "libfxset_gone.so.1", optional: true }],
    version: { pinned: "4.2" },
    compare: report,
    resolve: dlsym,
}

library! {
    /// A set whose second file of its own is installed nowhere.
    name: FxSetAbsent,
    sonames: [
        { soname: "libfxset_env.so.1", witness: "fxset_env_init" },
        { soname: "libfxset_gone.so.1", witness: "fxset_gone_value" },
    ],
    needs: ["libfxset_nvme.so.1", "libfxset_sum.so.1"],
    version: { pinned: "4.2" },
    compare: report,
    resolve: dlsym,
}

library! {
    /// `libfxset_sum.so.1`, which `FxSet` needs and does not declare, and `libfxpair_b.so.1`.
    name: FxSumPair,
    sonames: [
        { soname: "libfxset_sum.so.1", witness: "fxset_sum" },
        { soname: "libfxpair_b.so.1", witness: "fxpair_b" },
    ],
    version: { pinned: "1.0" },
    compare: report,
    resolve: dlsym,
}
