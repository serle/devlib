//! The check of a catalogue's signatures against a header, on a header written here: rows that
//! are the header's prototypes pass, and each kind of difference is refused by the C compiler.
//! Where there is no compiler, the test says so and passes.

use std::fs;
use std::panic::catch_unwind;
use std::path::Path;

use devlib::abi::{Prototype, Type};
use devlib::test_util::{Headers, absent};

const HEADER: &str = "\
#include <stdint.h>
struct pair { uint64_t first, second; };
typedef int (pair_fn)(void *);
struct pair *pair_make(const char *name, uint16_t port, uint32_t size);
unsigned long long pair_guid(const struct pair *pair);
int pair_each(struct pair *pair, pair_fn *f, void *arg);
void pair_free(struct pair *pair);
struct pair_ops { int (*swap)(struct pair *pair, uint32_t times); };
struct tail { uint64_t first; int count; uint8_t rest[]; };
";

const PAIR: Type = Type {
    rust: "pair",
    c: "struct pair",
    layout: Some((16, 8)),
    fields: &[("first", 0, Some(8)), ("second", 8, Some(8))],
    constants: &[],
};

const MAKE: Prototype = Prototype {
    name: "pair_make",
    returned: "*mut pair",
    args: &["*const c_char", "u16", "u32"],
    moves_ownership: false,
    undoes: false,
    documented: true,
    slot: None,
    calls_back: None,
    lends: None,
    dispatches: None,
    takes: None,
};
const GUID: Prototype = Prototype {
    name: "pair_guid",
    returned: "c_ulonglong",
    args: &["*const pair"],
    moves_ownership: false,
    undoes: false,
    documented: true,
    slot: None,
    calls_back: None,
    lends: None,
    dispatches: None,
    takes: None,
};
const EACH: Prototype = Prototype {
    name: "pair_each",
    returned: "c_int",
    args: &["*mut pair", "pair_fn", "*mut c_void"],
    moves_ownership: false,
    undoes: false,
    documented: true,
    slot: None,
    calls_back: None,
    lends: None,
    dispatches: None,
    takes: None,
};
const FREE: Prototype = Prototype {
    name: "pair_free",
    returned: "()",
    args: &["*mut pair"],
    moves_ownership: false,
    undoes: false,
    documented: true,
    slot: None,
    calls_back: None,
    lends: None,
    dispatches: None,
    takes: None,
};
const OPS: Type = Type {
    rust: "pair_ops",
    c: "struct pair_ops",
    layout: Some((8, 8)),
    fields: &[("swap", 0, Some(8))],
    constants: &[],
};
/// A slot: a function pointer the header keeps in a structure.
const SWAP: Prototype = Prototype {
    name: "pair_swap",
    returned: "c_int",
    args: &["*mut pair", "u32"],
    moves_ownership: false,
    undoes: false,
    documented: true,
    slot: Some(("pair_ops", "swap")),
    calls_back: None,
    lends: None,
    dispatches: None,
    takes: None,
};

#[test]
fn a_row_that_differs_from_the_headers_prototype_is_refused() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("prototypes");
    fs::create_dir_all(&dir).expect("a folder for the header");
    fs::write(dir.join("pair.h"), HEADER).expect("the header is written");
    let flags = [format!("-I{}", dir.display())];
    let headers = Headers {
        family: "pair",
        dir: &dir,
        headers: &["<pair.h>"],
        flags: &flags,
    };
    let check =
        |rows: &[Prototype]| headers.prototypes(&[&[PAIR, OPS]], &[("pair_fn", "pair_fn *")], rows);
    match check(&[MAKE, GUID, EACH, FREE, SWAP]) {
        Ok(rows) => assert_eq!(rows, 5),
        Err(skipped) => return absent(&skipped.to_string()),
    }
    let wrong = [
        // Two arguments in the other order.
        Prototype {
            args: &["*const c_char", "u32", "u16"],
            ..MAKE
        },
        // A `u16` where the header has a `u32`.
        Prototype {
            args: &["*const c_char", "u16", "u16"],
            ..MAKE
        },
        // An argument left out.
        Prototype {
            args: &["*const c_char", "u16"],
            ..MAKE
        },
        // A pointer that lost its `const`.
        Prototype {
            args: &["*mut c_char", "u16", "u32"],
            ..MAKE
        },
        // Another C type of the same size.
        Prototype {
            returned: "u64",
            ..GUID
        },
        // Something returned where the header returns nothing.
        Prototype {
            returned: "c_int",
            ..FREE
        },
        // A slot whose field takes another argument.
        Prototype {
            args: &["*mut pair", "u16"],
            ..SWAP
        },
        // A slot the structure does not hold.
        Prototype {
            slot: Some(("pair_ops", "swap_gone")),
            ..SWAP
        },
        // A function the header does not declare.
        Prototype {
            name: "pair_gone",
            ..FREE
        },
    ];
    for row in wrong {
        let refused = catch_unwind(|| check(&[row]));
        assert!(refused.is_err(), "{row:?} is not the header's prototype");
    }
    let absent_header = Headers {
        headers: &["<pair_gone.h>"],
        ..headers
    };
    let skipped = absent_header
        .prototypes(&[], &[], &[FREE])
        .expect_err("no such header");
    assert_eq!(skipped.to_string(), "<pair_gone.h> is not installed");
}

/// A structure whose last named field is narrower than the padding after it.
const TAIL: Type = Type {
    rust: "tail",
    c: "struct tail",
    layout: Some((16, 8)),
    fields: &[
        ("first", 0, Some(8)),
        ("count", 8, Some(4)),
        ("rest", 12, Some(0)),
    ],
    constants: &[],
};

#[test]
fn a_field_of_another_width_is_refused_though_every_offset_agrees() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("layouts");
    fs::create_dir_all(&dir).expect("a folder for the header");
    fs::write(dir.join("pair.h"), HEADER).expect("the header is written");
    let flags = [format!("-I{}", dir.display())];
    let headers = Headers {
        family: "tail",
        dir: &dir,
        headers: &["<pair.h>"],
        flags: &flags,
    };
    match headers.layouts(&[&[PAIR, OPS, TAIL]]) {
        // A size and an alignment per type, and a line per field.
        Ok(lines) => assert_eq!(lines, 3 + 2 + 1 + 3),
        Err(skipped) => return absent(&skipped.to_string()),
    }
    // The C `int` written as a `u64`: it starts where the header's does, and the type is the
    // size the header's is, since the four bytes after it are padding.
    let wide = Type {
        fields: &[("first", 0, Some(8)), ("count", 8, Some(8))],
        ..TAIL
    };
    let said = catch_unwind(|| headers.layouts(&[&[wide]]))
        .expect_err("a field twice as wide as the header's");
    let said = said.downcast_ref::<String>().expect("the assertion's text");
    assert!(
        said.contains("struct tail.count at 8 size 8") && said.contains("at 8 size 4"),
        "{said}"
    );
}
