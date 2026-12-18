//! The union of rows: every row of every consumer linked in, folded once at the first
//! bind to the floor of each library; one unmet row refuses the library for every consumer. Two
//! consumer modules stand for two crates here; `tests/linkers.rs` links two real crates.

use core::sync::atomic::AtomicBool;
use worldports_host::Host;

use devlib::__private::fixtures::{self as fx, harness};
use devlib::__private::union;
use devlib::{LoadError, Requirement, Version};

/// A consumer that needs 1.1.0 of libfxtick.
mod alpha {
    use devlib::{Requirement, Version};

    #[used]
    #[unsafe(link_section = "devlib_rows")]
    pub static ROWS: [Requirement; 1] = [Requirement {
        library: "FxTickFloor",
        capability: "tick:count",
        consumer: "alpha",
        required: Version::number(10100),
    }];
}

/// A consumer that needs 1.3.0 of libfxtick, above the 1.2.0 the fixture is.
mod beta {
    use devlib::{Requirement, Version};

    #[used]
    #[unsafe(link_section = "devlib_rows")]
    pub static ROWS: [Requirement; 1] = [Requirement {
        library: "FxTickFloor",
        capability: "tick:twice",
        consumer: "beta",
        required: Version::number(10300),
    }];
}

#[used]
#[unsafe(link_section = "devlib_rows")]
static GLIBC_ROWS: [Requirement; 3] = [
    Requirement {
        library: "Glibc",
        capability: "libc:old",
        consumer: "gamma",
        required: Version::release("2.17"),
    },
    Requirement {
        library: "Glibc",
        capability: "libc:newer",
        consumer: "delta",
        required: Version::release("2.28"),
    },
    Requirement {
        library: "Glibc",
        capability: "libc:newer-too",
        consumer: "epsilon",
        required: Version::release("2.28.0"),
    },
];

const BETA_REFUSAL: LoadError = LoadError::DriverTooOld {
    library: "FxTickFloor",
    found: Version::number(10200),
    required: Version::number(10300),
    capability: "tick:twice",
    consumer: "beta",
};

#[test]
fn one_unmet_row_refuses_the_library_for_every_consumer() {
    if !harness::isolated("one_unmet_row_refuses_the_library_for_every_consumer", &[]) {
        return;
    }
    let rows = union::<fx::FxTickFloor>();
    assert_eq!(
        rows.len(),
        2,
        "both consumers' rows, devlib's anchor excluded: {rows:?}"
    );
    assert!(rows.contains(&alpha::ROWS[0]) && rows.contains(&beta::ROWS[0]));
    assert_eq!(
        fx::FxTickFloor::open_by(&Host, harness::soon(&Host)).err(),
        Some(BETA_REFUSAL)
    );
    // alpha's own row is met, and alpha is refused all the same: one copy, one check.
    let flag: &'static worldports::WorldCell<AtomicBool> =
        Box::leak(Box::new(worldports::WorldCell::new()));
    let r =
        harness::resolve::<fx::FxTickFloor>(&Host, &alpha::ROWS, None, &[("fxtick", &[])], flag);
    assert_eq!(r.err(), Some(BETA_REFUSAL));
    assert_eq!(
        BETA_REFUSAL.to_string(),
        "FxTickFloor: found 10200, required 10300, set by tick:twice (beta)"
    );
}

#[test]
fn the_floor_is_the_highest_row_and_the_first_on_a_tie() {
    let glibc = fx::Glibc::open_by(&Host, harness::soon(&Host)).expect("every row is met");
    let floor = glibc.floor().expect("rows are linked");
    assert_eq!(
        (floor.consumer, floor.capability),
        ("delta", "libc:newer"),
        "2.28 and 2.28.0 are one version; the first row of it sets the floor"
    );
    assert_eq!(union::<fx::Glibc>().len(), 3);
}

#[test]
fn a_declarations_own_rows_are_in_the_union() {
    assert_eq!(
        union::<fx::FxOld>(),
        [Requirement {
            library: "FxOld",
            capability: "fxold:version-call",
            consumer: "devlib",
            required: Version::number(20000),
        }]
    );
    assert!(
        union::<fx::FxTick>().is_empty(),
        "no row names FxTick in this binary"
    );
}
