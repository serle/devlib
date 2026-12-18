//! The range a test on a real drive keeps to, with no drive: a range is read from the text of
//! its file, hands out its own blocks by their numbers on the drive, and refuses every other.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use common::range::{Range, RangeError};

const FILE: &str = "label: spare-a\nserial: S123\npci: 0000:aa:00.0\nnsid: 1\nlba_size: 512\n\
                    start_lba: 1000\nlba_count: 64\n";

#[test]
fn a_range_hands_out_its_own_blocks_and_no_other() {
    let range = Range::parse("a.range", FILE).expect("a range");
    assert_eq!(
        (
            range.label.as_str(),
            range.serial.as_str(),
            range.pci.as_str()
        ),
        ("spare-a", "S123", "0000:aa:00.0")
    );
    assert_eq!(
        (
            range.nsid,
            range.lba_size,
            range.start(),
            range.end(),
            range.count()
        ),
        (1, 512, 1000, 1064, 64)
    );

    let first = range.span(0, 8).expect("its first eight");
    let last = range.last(8).expect("its last eight");
    let whole = range.span(0, 64).expect("all of it");
    assert_eq!((first.lba(), first.blocks()), (1000, 8));
    assert_eq!((last.lba(), last.blocks()), (1056, 8));
    assert_eq!((whole.lba(), whole.blocks()), (1000, 64));

    for (offset, blocks) in [
        (64, 1),           // the block after the last
        (57, 8),           // starts inside, ends one past
        (0, 65),           // one more than there is
        (63, u32::MAX),    // far past
        (u64::MAX, 1),     // an offset that wraps
        (u64::MAX - 3, 8), // a sum that wraps
        (0, 0),            // no blocks
    ] {
        let refused = range.span(offset, blocks).expect_err("outside");
        assert!(
            refused.to_string().contains("not inside `spare-a`"),
            "{refused}"
        );
    }
    assert!(range.last(65).is_err(), "more than the range has");

    assert!(range.holds(1000, 64) && range.holds(1063, 1));
    assert!(!range.holds(999, 1), "the block before");
    assert!(!range.holds(1064, 1), "the block after");
    assert!(!range.holds(1000, 65) && !range.holds(1000, 0));
    assert!(!range.holds(u64::MAX, 2), "a sum that wraps");
}

#[test]
fn ranges_that_share_a_block_are_told_apart_from_neighbours() {
    let a = Range::parse("a.range", FILE).expect("a range");
    let next = Range::parse("b.range", &FILE.replace("1000", "1064")).expect("a range");
    let into = Range::parse("c.range", &FILE.replace("1000", "1063")).expect("a range");
    assert!(!a.overlaps(&next) && !next.overlaps(&a), "neighbours");
    assert!(a.overlaps(&into) && into.overlaps(&a), "one block shared");
    assert!(a.overlaps(&a));
}

#[test]
fn a_file_that_is_no_range_says_why() {
    let no_count = FILE.replace("lba_count: 64\n", "");
    assert!(matches!(
        Range::parse("a.range", &no_count),
        Err(RangeError::Missing {
            key: "lba_count",
            ..
        })
    ));
    let words = FILE.replace("start_lba: 1000", "start_lba: here");
    assert!(matches!(
        Range::parse("a.range", &words),
        Err(RangeError::NotANumber {
            key: "start_lba",
            ..
        })
    ));
    let nothing = FILE.replace("lba_count: 64", "lba_count: 0");
    assert!(matches!(
        Range::parse("a.range", &nothing),
        Err(RangeError::NoBlocks { .. })
    ));
    let wraps = FILE.replace("start_lba: 1000", "start_lba: 18446744073709551615");
    assert!(matches!(
        Range::parse("a.range", &wraps),
        Err(RangeError::NoBlocks { .. })
    ));
    let missing = Range::read(std::path::Path::new("/nonexistent/a.range"));
    assert!(matches!(missing, Err(RangeError::Unread { .. })));
}
