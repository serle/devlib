//! The source lane: every row's `dispatches:` against libibverbs's own code.
//!
//! The library calls no function of the program's: a request's `wr_id` comes back as data,
//! from the provider's `poll_cq` slot, which the header's inline `ibv_poll_cq` is the one
//! caller of. `tests/doors.txt` pins that line, and which row reaches it. The catalogue and
//! the list are held to each other on every machine; the list is held to the installed
//! header where `IBVERBS_SOURCE` names its directory or it is at `/usr/include`. Where the
//! header is not installed the lane says what it skipped.

use std::path::PathBuf;

use devlib::test_util::{Doors, absent};
use devlib_ibverbs::{Ibverbs, abi};

const LIST: &str = include_str!("doors.txt");

/// The catalogue and the list say the same.
#[test]
fn every_dispatch_a_row_declares_has_a_line_of_source_behind_it() {
    let line = Doors::parse(LIST).assert_catalogue(
        Ibverbs::PROTOTYPES,
        Ibverbs::DISPATCHERS,
        &abi::CALLBACKS,
    );
    println!("{line}");
}

/// The list and the installed source say the same.
#[test]
fn the_pinned_call_sites_are_where_the_installed_source_has_them() {
    let root = std::env::var_os("IBVERBS_SOURCE")
        .map_or_else(|| PathBuf::from("/usr/include"), PathBuf::from);
    if !root.join("infiniband/verbs.h").is_file() {
        return absent(&format!(
            "libibverbs's source is not at {} (set IBVERBS_SOURCE): the call sites were not compared",
            root.display()
        ));
    }
    println!("{}", Doors::parse(LIST).assert_source(&root));
}
