//! Which formats and modifiers the compositor takes, best first.

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::types::{Fourcc, Modifier};
use crate::wire::Malformed;
use crate::wire::zwp_linux_dmabuf_feedback_v1::tranche_flags;

/// The formats and modifiers a compositor takes, best first, and the GPU it draws with: a
/// counted copy of what it last said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Formats(Arc<Inner>);

#[derive(Debug, PartialEq, Eq)]
struct Inner {
    device: u64,
    pairs: Vec<(Fourcc, Modifier)>,
}

impl Formats {
    /// The modifiers it takes with `format`, best first.
    pub fn modifiers(&self, format: Fourcc) -> impl Iterator<Item = Modifier> {
        self.0
            .pairs
            .iter()
            .filter_map(move |(of, modifier)| (*of == format).then_some(*modifier))
    }

    /// Every format with each of its modifiers, best first.
    #[must_use]
    pub fn pairs(&self) -> &[(Fourcc, Modifier)] {
        &self.0.pairs
    }

    /// The device number (`st_rdev`) of a node of the GPU the compositor draws with, of either
    /// kind: the GPU an image must be readable by.
    #[must_use]
    pub fn device(&self) -> u64 {
        self.0.device
    }
}

/// One group of formats, as the compositor sends it.
#[derive(Debug, Default)]
struct Tranche {
    device: Option<u64>,
    flags: u32,
    pairs: Vec<(Fourcc, Modifier)>,
}

/// The formats as they arrive: a table, then groups that index it.
#[derive(Debug, Default)]
pub(crate) struct Arriving {
    table: Vec<(Fourcc, Modifier)>,
    open: Tranche,
    groups: Vec<Tranche>,
}

/// Bytes of one row of the table: a format, four unused, a modifier.
const ROW: usize = 16;

impl Arriving {
    /// Takes the table's bytes, in place of an older one.
    pub(crate) fn table(&mut self, bytes: &[u8]) -> Result<(), Malformed> {
        let (rows, []) = bytes.as_chunks::<ROW>() else {
            return Err(Malformed("a format table that is no whole number of rows"));
        };
        self.table.clear();
        self.table.extend(rows.iter().map(|row| {
            let [a, b, c, d, _, _, _, _, modifier @ ..] = *row;
            (
                Fourcc(u32::from_ne_bytes([a, b, c, d])),
                Modifier(u64::from_ne_bytes(modifier)),
            )
        }));
        Ok(())
    }

    pub(crate) fn device(&mut self, dev: &[u8]) -> Result<(), Malformed> {
        let dev = dev
            .try_into()
            .map_err(|_| Malformed("a device number that is not eight bytes"))?;
        self.open.device = Some(u64::from_ne_bytes(dev));
        Ok(())
    }

    pub(crate) fn flags(&mut self, flags: u32) {
        self.open.flags = flags;
    }

    pub(crate) fn indices(&mut self, bytes: &[u8]) -> Result<(), Malformed> {
        let (indices, []) = bytes.as_chunks::<2>() else {
            return Err(Malformed("format indices that are no whole number"));
        };
        for index in indices {
            let row = self
                .table
                .get(usize::from(u16::from_ne_bytes(*index)))
                .ok_or(Malformed("a format index past the table's end"))?;
            self.open.pairs.push(*row);
        }
        Ok(())
    }

    pub(crate) fn group_done(&mut self) {
        self.groups.push(core::mem::take(&mut self.open));
    }

    /// The whole list, now that it has all come. The table is kept: the compositor need not
    /// send it again with the next list.
    ///
    /// A group the monitor could read directly may hold pairs the compositor's GPU cannot, and
    /// an image of one of those would be refused, so only the pairs that GPU takes are kept; the
    /// order is the compositor's.
    pub(crate) fn done(&mut self) -> Result<Formats, Malformed> {
        let groups = core::mem::take(&mut self.groups);
        let drawn = |group: &&Tranche| group.flags & tranche_flags::SAMPLING != 0;
        let device = groups
            .iter()
            .find(drawn)
            .and_then(|group| group.device)
            .ok_or(Malformed(
                "no formats for the GPU the compositor draws with",
            ))?;
        let readable: BTreeSet<_> = groups.iter().filter(drawn).flat_map(|g| &g.pairs).collect();
        let mut seen = BTreeSet::new();
        let pairs = groups
            .iter()
            .flat_map(|group| &group.pairs)
            .filter(|pair| readable.contains(pair) && seen.insert(**pair))
            .copied()
            .collect();
        Ok(Formats(Arc::new(Inner { device, pairs })))
    }
}
