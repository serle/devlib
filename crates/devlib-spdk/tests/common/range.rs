//! The blocks a test on a real drive may write. Through SPDK a drive has no partitions, only
//! blocks from 0 to its end, so the range a test was given is all that stands between it and
//! what else the drive holds. A [`Range`] is read from the file the machine's rig wrote when
//! it handed the drive over, and a [`Span`] of it is the only way to name blocks for a write.

use std::fs;
use std::path::Path;

/// Why a range file gave no range.
#[derive(Debug, thiserror::Error)]
pub enum RangeError {
    /// The file could not be read.
    #[error("{path}: {source}")]
    Unread {
        path: String,
        #[source]
        source: std::io::Error,
    },
    /// A line the range needs is not there.
    #[error("{path}: no `{key}:` line")]
    Missing { path: String, key: &'static str },
    /// A value that must be a number is not one.
    #[error("{path}: `{key}: {value}` is no number")]
    NotANumber {
        path: String,
        key: &'static str,
        value: String,
    },
    /// No blocks, or blocks past what 64 bits can number.
    #[error("{path}: {count} blocks from {start} is no range")]
    NoBlocks {
        path: String,
        start: u64,
        count: u64,
    },
}

/// Blocks that are not all inside the range they were asked of.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("{blocks} block(s) at offset {offset} are not inside `{label}`, which has {count}")]
pub struct Outside {
    label: String,
    offset: u64,
    blocks: u32,
    count: u64,
}

/// One labelled range of a drive's blocks, as its file gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Range {
    /// The range's name.
    pub label: String,
    /// The serial number of the drive the range is on.
    pub serial: String,
    /// The drive's PCI address.
    pub pci: String,
    /// The namespace the blocks are numbered in.
    pub nsid: u32,
    /// The size of a block, in bytes.
    pub lba_size: u32,
    start: u64,
    count: u64,
}

/// A run of blocks inside one [`Range`], by the drive's own numbering. Only [`Range::span`]
/// makes one, so a function that takes a `Span` cannot be handed blocks outside a range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    lba: u64,
    blocks: u32,
}

impl Span {
    /// The first block, as the drive numbers it.
    pub const fn lba(self) -> u64 {
        self.lba
    }

    /// How many blocks.
    pub const fn blocks(self) -> u32 {
        self.blocks
    }
}

impl Range {
    /// Reads a range from `path`: lines of `key: value`, of which `label`, `serial`, `pci`,
    /// `nsid`, `lba_size`, `start_lba` and `lba_count` are needed.
    ///
    /// # Errors
    ///
    /// The file cannot be read, lacks one of those lines, holds a value that is no number,
    /// or describes no blocks.
    pub fn read(path: &Path) -> Result<Self, RangeError> {
        let name = path.display().to_string();
        let text = fs::read_to_string(path).map_err(|source| RangeError::Unread {
            path: name.clone(),
            source,
        })?;
        Self::parse(&name, &text)
    }

    /// Reads a range from the text of its file; `path` is for the error's words.
    ///
    /// # Errors
    ///
    /// As [`read`](Self::read), less the file.
    pub fn parse(path: &str, text: &str) -> Result<Self, RangeError> {
        let word = |key: &'static str| {
            text.lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(k, _)| k.trim() == key)
                .map(|(_, value)| value.trim().to_owned())
                .ok_or(RangeError::Missing {
                    path: path.to_owned(),
                    key,
                })
        };
        let number = |key: &'static str| {
            let value = word(key)?;
            value.parse::<u64>().map_err(|_| RangeError::NotANumber {
                path: path.to_owned(),
                key,
                value,
            })
        };
        let small = |key: &'static str| {
            let value = number(key)?;
            u32::try_from(value).map_err(|_| RangeError::NotANumber {
                path: path.to_owned(),
                key,
                value: value.to_string(),
            })
        };
        let (start, count) = (number("start_lba")?, number("lba_count")?);
        if count == 0 || start.checked_add(count).is_none() {
            return Err(RangeError::NoBlocks {
                path: path.to_owned(),
                start,
                count,
            });
        }
        Ok(Self {
            label: word("label")?,
            serial: word("serial")?,
            pci: word("pci")?,
            nsid: small("nsid")?,
            lba_size: small("lba_size")?,
            start,
            count,
        })
    }

    /// The first block of the range, as the drive numbers it.
    pub const fn start(&self) -> u64 {
        self.start
    }

    /// One past its last block.
    pub const fn end(&self) -> u64 {
        self.start + self.count
    }

    /// How many blocks it has.
    pub const fn count(&self) -> u64 {
        self.count
    }

    /// `blocks` blocks from the range's block number `offset`.
    ///
    /// # Errors
    ///
    /// [`Outside`], where there are no blocks or not all of them are inside the range.
    pub fn span(&self, offset: u64, blocks: u32) -> Result<Span, Outside> {
        let inside = blocks > 0
            && offset
                .checked_add(u64::from(blocks))
                .is_some_and(|end| end <= self.count);
        if !inside {
            return Err(Outside {
                label: self.label.clone(),
                offset,
                blocks,
                count: self.count,
            });
        }
        Ok(Span {
            lba: self.start + offset,
            blocks,
        })
    }

    /// The range's last `blocks` blocks.
    ///
    /// # Errors
    ///
    /// [`Outside`], where the range has fewer.
    pub fn last(&self, blocks: u32) -> Result<Span, Outside> {
        match self.count.checked_sub(u64::from(blocks)) {
            Some(offset) => self.span(offset, blocks),
            None => self.span(u64::MAX, blocks),
        }
    }

    /// Whether `blocks` blocks from the drive's block `lba` are all inside the range: what a
    /// record of commands already made is checked with.
    pub fn holds(&self, lba: u64, blocks: u64) -> bool {
        blocks > 0
            && lba >= self.start
            && lba.checked_add(blocks).is_some_and(|end| end <= self.end())
    }

    /// Whether the two ranges share a block.
    pub const fn overlaps(&self, other: &Self) -> bool {
        self.start < other.end() && other.start < self.end()
    }
}
