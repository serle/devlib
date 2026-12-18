//! `LoadError`: why a library, or a table over it, is refused.

use core::fmt;
use core::num::NonZeroI32;

use crate::Version;

/// Why a library, or a table over it, is refused.
///
/// `library` is the declaration's name (`"Cuda"`), or a device's component; for a device that is
/// absent, its kind and name (`"RDMA device mlx5_0"`). The report prints the sonames.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LoadError {
    /// The library is absent (`symbol: None`), or lacks an entry its floor guarantees.
    #[error(fmt = not_offered)]
    NotOffered {
        /// The declaration's name, or a device's component; for a device that is absent, its
        /// kind and name (`"RDMA device mlx5_0"`).
        library: &'static str,
        /// The missing entry; `None` when the library itself is absent.
        symbol: Option<&'static str>,
    },
    /// The library is present and below the floor.
    #[error("{library}: found {found}, required {required}, set by {capability} ({consumer})")]
    DriverTooOld {
        /// The declaration's name, or a device's component.
        library: &'static str,
        /// The version found.
        found: Version,
        /// The floor: the version the row that sets it requires.
        required: Version,
        /// The capability of the row that sets the floor.
        capability: &'static str,
        /// The consumer of the row that sets the floor.
        consumer: &'static str,
    },
    /// The library is not the release this build binds (`symbol: None`), or a copy of it was
    /// found in the wrong place (`symbol: Some`, both versions the unread one).
    #[error(fmt = mismatch)]
    Mismatch {
        /// The declaration's name, or a device's component.
        library: &'static str,
        /// What was found.
        found: Version,
        /// What this build binds.
        expected: Version,
        /// For a refusal about where a copy was found, the symbol or soname found in the wrong
        /// place: two copies, a preload, an entry from another object, a static copy of a
        /// library resolved by node or of one with a pinned version, or one soname in the
        /// process while another is not. `None`
        /// for a version refusal.
        symbol: Option<&'static str>,
    },
    /// A call devlib made into the library while it opened answered a failure, or the world
    /// refused it: the version function, or the getter.
    #[error(fmt = call_failed)]
    CallFailed {
        /// The declaration's name.
        library: &'static str,
        /// The call, as its world is told it (`cuda.cuDriverGetVersion`).
        entry: &'static str,
        /// The failure's code, as the call's own convention reads it.
        code: NonZeroI32,
        /// The code's name, where the call's declaration lists it (`ENOMEM`).
        name: Option<&'static str>,
    },
    /// Another thread of this world is binding the library, or resolving the table, at this
    /// moment: nothing is refused, and a later call answers. Never cached.
    #[error("{library}: another thread is binding it; not yet")]
    NotYet {
        /// The declaration's name, or the table's.
        library: &'static str,
    },
    /// The world's cache handed back a value another world's loader made: the world keeps one
    /// cache for two loaders, which `World::cached` forbids.
    #[error("{library}: cached by another world's loader: a world keeps its own cache")]
    OtherLoader {
        /// The declaration's name, or the table's.
        library: &'static str,
    },
}

/// `NotOffered`'s line: the library is absent, or lacks one entry.
fn not_offered(
    library: &&'static str,
    symbol: &Option<&'static str>,
    f: &mut fmt::Formatter<'_>,
) -> fmt::Result {
    match symbol {
        None => write!(f, "{library}: not offered"),
        Some(s) => write!(f, "{library}: not offered: no {s}"),
    }
}

/// `Mismatch`'s line: another release, or a copy found in the wrong place.
fn mismatch(
    library: &&'static str,
    found: &Version,
    expected: &Version,
    symbol: &Option<&'static str>,
    f: &mut fmt::Formatter<'_>,
) -> fmt::Result {
    match symbol {
        None => write!(f, "{library}: found {found}, this build binds {expected}"),
        Some(s) => write!(
            f,
            "{library}: {s} found in the wrong place: two copies, a preload, an entry from another \
             object, one soname in the process without the others, or a static copy of a \
             library resolved by node or bound by its release's name (a static copy carries \
             no symbol versions and no soname: link it shared)"
        ),
    }
}

/// `CallFailed`'s line: the code by its name where the call's declaration lists it.
fn call_failed(
    library: &&'static str,
    entry: &&'static str,
    code: &NonZeroI32,
    name: &Option<&'static str>,
    f: &mut fmt::Formatter<'_>,
) -> fmt::Result {
    match name {
        Some(name) => write!(f, "{library}: {entry} failed: {name} ({code})"),
        None => write!(f, "{library}: {entry} failed with code {code}"),
    }
}

#[cfg(test)]
mod tests {
    use core::num::NonZeroI32;

    use super::LoadError;
    use crate::Version;

    #[test]
    fn each_refusal_reads_as_one_line() {
        let (found, required) = (Version::number(12_020), Version::number(12_040));
        let code = NonZeroI32::new(12).expect("not zero");
        let lines = [
            (
                LoadError::NotOffered {
                    library: "Cuda",
                    symbol: None,
                },
                "Cuda: not offered".to_owned(),
            ),
            (
                LoadError::NotOffered {
                    library: "Cuda",
                    symbol: Some("cuInit"),
                },
                "Cuda: not offered: no cuInit".to_owned(),
            ),
            (
                LoadError::DriverTooOld {
                    library: "Cuda",
                    found,
                    required,
                    capability: "graphs",
                    consumer: "stage",
                },
                format!("Cuda: found {found}, required {required}, set by graphs (stage)"),
            ),
            (
                LoadError::Mismatch {
                    library: "Dpdk",
                    found,
                    expected: required,
                    symbol: None,
                },
                format!("Dpdk: found {found}, this build binds {required}"),
            ),
            (
                LoadError::CallFailed {
                    library: "Cuda",
                    entry: "cuda.cuDriverGetVersion",
                    code,
                    name: Some("ENOMEM"),
                },
                "Cuda: cuda.cuDriverGetVersion failed: ENOMEM (12)".to_owned(),
            ),
            (
                LoadError::CallFailed {
                    library: "Cuda",
                    entry: "cuda.cuDriverGetVersion",
                    code,
                    name: None,
                },
                "Cuda: cuda.cuDriverGetVersion failed with code 12".to_owned(),
            ),
            (
                LoadError::NotYet { library: "Cuda" },
                "Cuda: another thread is binding it; not yet".to_owned(),
            ),
            (
                LoadError::OtherLoader { library: "Cuda" },
                "Cuda: cached by another world's loader: a world keeps its own cache".to_owned(),
            ),
        ];
        for (error, line) in lines {
            assert_eq!(error.to_string(), line);
        }
        let wrong_place = LoadError::Mismatch {
            library: "Dpdk",
            found,
            expected: required,
            symbol: Some("rte_version"),
        }
        .to_string();
        assert!(
            wrong_place.starts_with("Dpdk: rte_version found in the wrong place: two copies,")
                && wrong_place.ends_with("link it shared)"),
            "{wrong_place}"
        );
    }
}
