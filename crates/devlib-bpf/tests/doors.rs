//! The source lane: every row's `dispatches:`, and every call of a callback type the
//! catalogue declares, against libbpf's own source.
//!
//! `tests/doors.txt` pins where libbpf 1.6.3 calls the program's callbacks, and which rows reach
//! each place. The catalogue and the list are held to each other on every machine. The list is
//! held to the library's source where `LIBBPF_SOURCE` names its directory or it is at
//! `~/.local/src/libbpf-1.6.3/libbpf-1.6.3`: a call site that moved, a new one in any file of the directories the list
//! names, or a row whose answer has no line behind it fails. Where the source is not
//! installed the lane says what it skipped.

use std::path::PathBuf;

use devlib::test_util::{Doors, absent};
use devlib_bpf::{Bpf, abi};

const LIST: &str = include_str!("doors.txt");

/// The catalogue and the list say the same.
#[test]
fn every_dispatch_a_row_declares_has_a_line_of_source_behind_it() {
    let line =
        Doors::parse(LIST).assert_catalogue(Bpf::PROTOTYPES, Bpf::DISPATCHERS, &abi::CALLBACKS);
    println!("{line}");
}

/// The list and the installed source say the same.
#[test]
fn the_pinned_call_sites_are_where_the_installed_source_has_them() {
    let root = std::env::var_os("LIBBPF_SOURCE").map_or_else(
        || {
            let home = std::env::var_os("HOME").expect("HOME");
            PathBuf::from(home).join(".local/src/libbpf-1.6.3/libbpf-1.6.3")
        },
        PathBuf::from,
    );
    if !root.join("src/ringbuf.c").is_file() {
        return absent(&format!(
            "libbpf's source is not at {} (set LIBBPF_SOURCE): the call sites were not compared",
            root.display()
        ));
    }
    println!("{}", Doors::parse(LIST).assert_source(&root));
}
