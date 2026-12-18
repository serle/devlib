//! The source lane: every row's `dispatches:`, and every call of a callback type the
//! catalogue declares, against SPDK's own source.
//!
//! `tests/doors.txt` pins where SPDK 26.01 calls the program's callbacks, and which rows reach
//! each place. The catalogue and the list are held to each other on every machine. The list is
//! held to the library's source where `SPDK_SOURCE` names its directory or it is at
//! `~/.local/src/spdk-26.01/src`: a call site that moved, a new one in any file of the directories the list
//! names, or a row whose answer has no line behind it fails. Where the source is not
//! installed the lane says what it skipped.

use std::path::PathBuf;

use devlib::test_util::{Doors, absent};
use devlib_spdk::{Spdk, abi};

const LIST: &str = include_str!("doors.txt");

/// The catalogue and the list say the same.
#[test]
fn every_dispatch_a_row_declares_has_a_line_of_source_behind_it() {
    let line =
        Doors::parse(LIST).assert_catalogue(Spdk::PROTOTYPES, Spdk::DISPATCHERS, &abi::CALLBACKS);
    println!("{line}");
}

/// The list and the installed source say the same.
#[test]
fn the_pinned_call_sites_are_where_the_installed_source_has_them() {
    let root = std::env::var_os("SPDK_SOURCE").map_or_else(
        || {
            let home = std::env::var_os("HOME").expect("HOME");
            PathBuf::from(home).join(".local/src/spdk-26.01/src")
        },
        PathBuf::from,
    );
    if !root.join("lib/nvme/nvme_qpair.c").is_file() {
        return absent(&format!(
            "SPDK's source is not at {} (set SPDK_SOURCE): the call sites were not compared",
            root.display()
        ));
    }
    println!("{}", Doors::parse(LIST).assert_source(&root));
}
