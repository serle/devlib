//! How a test says what it skipped, and how a run refuses to skip.

use std::ffi::OsStr;

/// The variable that turns a skip into a failure.
const NO_SKIP: &str = "DEVLIB_NO_SKIP";

/// Whether the variable's value asks for no skip: set, to anything but nothing.
fn refused(value: Option<&OsStr>) -> bool {
    value.is_some_and(|value| !value.is_empty())
}

/// Says what a test skipped, and why: `skipped: <what>` on standard error. A full run on a
/// machine that has the library prints no such line.
///
/// A skipped test passes, so a library that stopped loading reads as one that is not
/// installed. A run on a machine known to have the library sets `DEVLIB_NO_SKIP`, and a skip
/// is then a failure.
///
/// # Panics
///
/// Where `DEVLIB_NO_SKIP` is set to anything but nothing, with what was to be skipped.
#[expect(clippy::print_stderr, reason = "a test says what it skipped")]
pub fn absent(what: &str) {
    assert!(
        !refused(std::env::var_os(NO_SKIP).as_deref()),
        "{NO_SKIP} is set, and this test would skip: {what}"
    );
    eprintln!("skipped: {what}");
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::refused;

    #[test]
    fn a_skip_is_refused_only_where_the_variable_says_something() {
        assert!(!refused(None));
        assert!(!refused(Some(OsStr::new(""))));
        assert!(refused(Some(OsStr::new("1"))));
        assert!(refused(Some(OsStr::new("spdk"))));
    }
}
