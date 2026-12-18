//! What has come and is not read yet, and what is written and has not gone yet: bytes, and the
//! descriptors that travel beside them.

use std::collections::VecDeque;

use crate::wire::{Fd, Header, Malformed, ObjectId, Wire};

/// The bytes the in buffer holds: more than the longest message, whose length has 16 bits.
const IN: usize = 64 * 1024;
/// The bytes that may wait to be sent: about 150 frames.
const OUT: usize = 16 * 1024;
/// The descriptors that may wait, each way.
const FDS: usize = 64;
/// The most descriptors that go or come in one call, the limit the other implementations keep.
pub const FDS_PER_CALL: usize = 28;

/// What came: bytes up to the last whole read, and the descriptors that came with them.
#[derive(Debug)]
pub(super) struct Incoming<I> {
    bytes: Box<[u8]>,
    start: usize,
    end: usize,
    fds: VecDeque<I>,
}

impl<I> Incoming<I> {
    pub(super) fn new() -> Self {
        Self {
            bytes: vec![0; IN].into_boxed_slice(),
            start: 0,
            end: 0,
            fds: VecDeque::with_capacity(FDS),
        }
    }

    /// Where the next bytes go: never empty once every whole message is read.
    pub(super) fn space(&mut self) -> &mut [u8] {
        if self.start == self.end {
            (self.start, self.end) = (0, 0);
        } else if self.start > 0 && self.end > IN / 2 {
            self.bytes.copy_within(self.start..self.end, 0);
            (self.start, self.end) = (0, self.end - self.start);
        }
        &mut self.bytes[self.end..]
    }

    pub(super) fn came(
        &mut self,
        bytes: usize,
        fds: impl IntoIterator<Item = I>,
    ) -> Result<(), Malformed> {
        self.end = (self.end + bytes).min(IN);
        for fd in fds {
            if self.fds.len() == FDS {
                return Err(Malformed("too many descriptors waiting for their messages"));
            }
            self.fds.push_back(fd);
        }
        Ok(())
    }

    /// The next whole message's header and where its arguments are; `None` until it has come.
    pub(super) fn next(&mut self) -> Result<Option<(Header, core::ops::Range<usize>)>, Malformed> {
        let waiting = self.start..self.end;
        let Some(header) = Header::read(&self.bytes[waiting.clone()])? else {
            return Ok(None);
        };
        if header.len > waiting.len() {
            return Ok(None);
        }
        let body = self.start + crate::wire::HEADER..self.start + header.len;
        self.start += header.len;
        Ok(Some((header, body)))
    }

    /// The arguments [`next`](Self::next) told of.
    pub(super) fn body(&self, at: core::ops::Range<usize>) -> &[u8] {
        &self.bytes[at]
    }

    /// The next descriptor: the sender attaches each no later than its message's bytes.
    pub(super) fn fd(&mut self) -> Result<I, Malformed> {
        self.fds
            .pop_front()
            .ok_or(Malformed("a message without its descriptor"))
    }

    /// Closes every descriptor, once nothing more is read.
    pub(super) fn close(&mut self) {
        self.fds.clear();
        (self.start, self.end) = (0, 0);
    }
}

/// What is to be sent: whole messages, and each descriptor with the place of its message.
#[derive(Debug)]
pub(super) struct Outgoing<O> {
    bytes: Vec<u8>,
    start: usize,
    /// How many bytes were ever dropped from the front of `bytes`.
    dropped: u64,
    fds: VecDeque<(u64, O)>,
    /// How many descriptors the last [`offer`](Self::offer) went with.
    offered: usize,
}

/// What to send in one call: the descriptors go with the first byte.
#[derive(Debug)]
pub struct Offer<'a, O> {
    /// The bytes.
    pub bytes: &'a [u8],
    fds: &'a VecDeque<(u64, O)>,
    count: usize,
}

impl<O> Offer<'_, O> {
    /// The descriptors, at most [`FDS_PER_CALL`].
    pub fn fds(&self) -> impl ExactSizeIterator<Item = &O> {
        self.fds.iter().take(self.count).map(|(_, fd)| fd)
    }
}

impl<O> Outgoing<O> {
    pub(super) fn new() -> Self {
        Self {
            bytes: Vec::with_capacity(OUT),
            start: 0,
            dropped: 0,
            fds: VecDeque::with_capacity(FDS),
            offered: 0,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.start == self.bytes.len()
    }

    /// Whether `bytes` more and `fds` more descriptors fit; room is made of what has gone.
    pub(super) fn has_room(&mut self, bytes: usize, fds: usize) -> bool {
        if self.fds.len() + fds > FDS || self.bytes.len() - self.start + bytes > OUT {
            return false;
        }
        if self.bytes.len() + bytes > OUT {
            self.bytes.drain(..self.start);
            self.dropped += self.start as u64;
            self.start = 0;
        }
        true
    }

    /// Writes a message. The caller has asked [`has_room`](Self::has_room).
    pub(super) fn write(&mut self, object: ObjectId, message: &impl Wire) {
        message.write(object, &mut self.bytes);
    }

    /// Writes a message built around a descriptor, which goes no later than its first byte.
    pub(super) fn write_with<M: Wire>(
        &mut self,
        object: ObjectId,
        fd: O,
        message: impl FnOnce(Fd) -> M,
    ) {
        self.fds
            .push_back((self.dropped + self.bytes.len() as u64, fd));
        self.write(object, &message(Fd));
    }

    /// What to send next: everything, or what comes before the message of a 29th descriptor.
    pub(super) fn offer(&mut self) -> Option<Offer<'_, O>> {
        if self.is_empty() {
            return None;
        }
        let end = match self.fds.get(FDS_PER_CALL) {
            Some((at, _)) => usize::try_from(at - self.dropped).unwrap_or(usize::MAX),
            None => self.bytes.len(),
        };
        self.offered = self.fds.len().min(FDS_PER_CALL);
        Some(Offer {
            bytes: &self.bytes[self.start..end],
            fds: &self.fds,
            count: self.offered,
        })
    }

    /// `bytes` of the last offer have gone, and every descriptor with them.
    pub(super) fn gone(&mut self, bytes: usize) {
        if bytes > 0 {
            self.fds.drain(..core::mem::take(&mut self.offered));
        }
        self.start = (self.start + bytes).min(self.bytes.len());
        if self.is_empty() {
            self.dropped += self.bytes.len() as u64;
            self.bytes.clear();
            self.start = 0;
        }
    }

    /// Drops everything, once nothing more is sent.
    pub(super) fn close(&mut self) {
        self.bytes.clear();
        self.start = 0;
        self.fds.clear();
        self.offered = 0;
    }
}
