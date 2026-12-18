//! Whether a range of the process is wholly on huge pages, asked one area at a time.

use std::io;

/// The smallest page a registration with no IOMMU may be on: SPDK records one physical address
/// per 2 MiB.
const HUGE: usize = 2 << 20;

/// Why a range is not taken for one of huge pages.
#[derive(Debug)]
pub(crate) enum NotHuge {
    /// The first address not on a huge page, with the size of its page; `None` where nothing is
    /// mapped.
    Page(usize, Option<usize>),
    /// The question failed.
    Unread(io::Error),
}

/// Checks that `len` bytes from `at` are mapped, every byte on a page of 2 MiB or more.
///
/// `area` answers the area of the address space an address lies in: where it ends, and the size
/// of its pages.
///
/// # Errors
///
/// The first address that is not, or `area`'s own failure.
pub(crate) fn huge_backed(
    at: usize,
    len: usize,
    mut area: impl FnMut(usize) -> io::Result<Option<(usize, usize)>>,
) -> Result<(), NotHuge> {
    let end = at.saturating_add(len);
    let mut covered = at;
    while covered < end {
        match area(covered).map_err(NotHuge::Unread)? {
            // An area ends after the address it was asked of: the walk goes on.
            Some((stop, page)) if page >= HUGE && stop > covered => covered = stop,
            found => return Err(NotHuge::Page(covered, found.map(|(_, page)| page))),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{NotHuge, huge_backed};

    const BASE: usize = 0x7f00_0000_0000;

    /// 4 MiB each of plain pages, 2 MiB pages and 1 GiB pages; a hole; 2 MiB more.
    const AREAS: [(usize, usize, usize); 4] = [
        (BASE, BASE + 0x40_0000, 4 << 10),
        (BASE + 0x40_0000, BASE + 0x80_0000, 2 << 20),
        (BASE + 0x80_0000, BASE + 0xc0_0000, 1 << 30),
        (BASE + 0x100_0000, BASE + 0x120_0000, 2 << 20),
    ];

    fn check(at: usize, len: usize) -> Result<(), (usize, Option<usize>)> {
        let area = |address| {
            let found = AREAS.iter().find(|a| a.0 <= address && address < a.1);
            Ok(found.map(|a| (a.1, a.2)))
        };
        huge_backed(at, len, area).map_err(|why| match why {
            NotHuge::Page(page, size) => (page, size),
            NotHuge::Unread(why) => panic!("{why}"),
        })
    }

    #[test]
    fn a_range_is_huge_backed_only_when_every_byte_is_on_a_huge_page() {
        assert_eq!(check(BASE + 0x40_0000, 0x40_0000), Ok(()));
        // Across two huge mappings, one after the other.
        assert_eq!(check(BASE + 0x60_0000, 0x40_0000), Ok(()));
        // Plain pages.
        assert_eq!(check(BASE, 0x20_0000), Err((BASE, Some(4096))));
        // A hole after the last huge mapping before the next.
        assert_eq!(
            check(BASE + 0xa0_0000, 0x40_0000),
            Err((BASE + 0xc0_0000, None))
        );
        // Nothing mapped at all, and a range past the end.
        assert_eq!(check(0x1000_0000, 0x20_0000), Err((0x1000_0000, None)));
        assert_eq!(
            check(BASE + 0x100_0000, 0x40_0000),
            Err((BASE + 0x120_0000, None))
        );
    }
}
