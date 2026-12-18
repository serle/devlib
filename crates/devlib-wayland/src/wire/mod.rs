//! The protocol itself, with no I/O: the messages of every interface this crate speaks, each a
//! variant of its interface's `Request` or `Event`, read from bytes and written to them.
//!
//! A message is eight bytes of header and its arguments, in the machine's own byte order, and
//! always a multiple of four:
//!
//! ```text
//!  byte  0          4        6        8
//!        | object   | opcode | length | arguments ...                  |
//!        | u32      | u16    | u16    | ints 4 bytes; strings and      |
//!                                       arrays: length, bytes, padding
//! ```
//!
//! An argument that is a descriptor takes no bytes here: it travels beside the stream, and is
//! matched to its message by order ([`Fd`]).
//!
//! Each interface is a module of its protocol name ([`wl_surface`], [`xdg_toplevel`]), declared
//! at the one version this crate speaks ([`Interface::version`]). Every event of an interface is
//! declared, also the ignored ones, because only its declaration says whether a descriptor came
//! with it; a request is declared when this crate sends it. A test compares each with the
//! protocol's own XML.

use core::num::NonZeroU32;

mod protocol;

pub use protocol::*;

/// The bytes of a message's header.
pub const HEADER: usize = 8;

/// The number both sides of a connection agree stands for an object. The client picks its own
/// from 2 up; those the compositor picks start at [`ObjectId::SERVER`]; 1 is the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectId(NonZeroU32);

impl ObjectId {
    /// The connection itself, a `wl_display`.
    pub const DISPLAY: Self = Self(NonZeroU32::MIN);
    /// The first number the compositor picks.
    pub const SERVER: u32 = 0xff00_0000;

    /// The object numbered `id`; `None` for 0, which names nothing.
    #[must_use]
    pub const fn new(id: u32) -> Option<Self> {
        match NonZeroU32::new(id) {
            Some(id) => Some(Self(id)),
            None => None,
        }
    }

    /// Its number.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

/// The number of an object the message makes, of the interface its declaration names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NewId(pub ObjectId);

/// An object the message makes, of an interface the message itself names: what
/// `wl_registry.bind` sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bound {
    /// The interface's name.
    pub interface: Box<str>,
    /// The version asked for.
    pub version: u32,
    /// The object's number.
    pub id: ObjectId,
}

/// A descriptor argument: it takes no bytes. The descriptor is the next one of the queue the
/// connection's descriptors form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fd;

/// A signed number in 256ths: 24 bits before the point and 8 after.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Fixed(pub i32);

impl Fixed {
    /// Minus one, which some requests take for "none".
    pub const MINUS_ONE: Self = Self(-256);

    /// `n`, where it fits.
    #[must_use]
    pub fn whole(n: u32) -> Option<Self> {
        i32::try_from(n).ok()?.checked_mul(256).map(Self)
    }
}

/// What kind of argument, as the protocol's XML types it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgKind {
    /// `int`: a signed 32-bit number.
    Int,
    /// `uint`: an unsigned 32-bit number.
    Uint,
    /// `fixed`: a signed number in 256ths.
    Fixed,
    /// `string`: UTF-8, never null.
    String,
    /// `array`: bytes.
    Array,
    /// `object`, never null.
    Object,
    /// `object` with `allow-null`.
    ObjectOrNull,
    /// `new_id` of a stated interface.
    NewId,
    /// `new_id` with no interface stated: its name and version come with it.
    Bound,
    /// `fd`: a descriptor, beside the bytes.
    Fd,
}

/// One argument's declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arg {
    /// Its name.
    pub name: &'static str,
    /// Its kind.
    pub kind: ArgKind,
}

/// One message's declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message {
    /// Its name, as Rust writes it (`r#move`).
    ident: &'static str,
    /// Its place in its interface's list.
    pub opcode: u16,
    /// Its arguments, in order.
    pub args: &'static [Arg],
}

impl Message {
    /// Its name in the protocol.
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.ident.strip_prefix("r#").unwrap_or(self.ident)
    }

    /// How many descriptors come with it.
    #[must_use]
    pub fn fds(&self) -> usize {
        self.args.iter().filter(|a| a.kind == ArgKind::Fd).count()
    }
}

/// One enumeration's declaration: its name, and each constant's name and value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Constants {
    /// Its name.
    pub name: &'static str,
    /// Each constant's name, in capitals, and value.
    pub values: &'static [(&'static str, u32)],
}

/// One interface's declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interface {
    /// Its name.
    pub name: &'static str,
    /// The one version this crate binds and speaks.
    pub version: u32,
    /// The protocol file that declares it.
    pub file: &'static str,
    /// The requests this crate sends.
    pub requests: &'static [Message],
    /// Every event of that version.
    pub events: &'static [Message],
    /// The enumerations this crate reads or sends values of.
    pub constants: &'static [Constants],
}

/// Bytes or descriptors that are no message of the protocol: what was wrong with them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("malformed: {0}")]
pub struct Malformed(pub &'static str);

/// A message's header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// The object it is about.
    pub object: ObjectId,
    /// The message's opcode.
    pub opcode: u16,
    /// The whole message's bytes, header included.
    pub len: usize,
}

impl Header {
    /// The header `bytes` begin with; `None` while fewer than eight have come.
    ///
    /// # Errors
    ///
    /// `Malformed` for object 0, and for a length below the header's own or no multiple of four.
    pub fn read(bytes: &[u8]) -> Result<Option<Self>, Malformed> {
        let Some((head, _)) = bytes.split_first_chunk::<HEADER>() else {
            return Ok(None);
        };
        let [a, b, c, d, e, f, g, h] = *head;
        let object = ObjectId::new(u32::from_ne_bytes([a, b, c, d]))
            .ok_or(Malformed("a message about object 0"))?;
        let word = u32::from_ne_bytes([e, f, g, h]);
        let len = (word >> 16) as usize;
        if len < HEADER || !len.is_multiple_of(4) {
            return Err(Malformed("a message's length"));
        }
        Ok(Some(Self {
            object,
            opcode: (word & 0xffff) as u16,
            len,
        }))
    }
}

/// Reads a message's arguments in order.
#[derive(Debug)]
pub struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    /// A reader of `body`, a message's bytes after its header.
    #[must_use]
    pub fn new(body: &'a [u8]) -> Self {
        Self { rest: body }
    }

    /// Ends the reading: every byte has been an argument's.
    ///
    /// # Errors
    ///
    /// `Malformed` where bytes are left.
    pub fn finish(&self) -> Result<(), Malformed> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(Malformed("a message longer than its arguments"))
        }
    }

    fn word(&mut self) -> Result<[u8; 4], Malformed> {
        let (word, rest) = self
            .rest
            .split_first_chunk()
            .ok_or(Malformed("a message shorter than its arguments"))?;
        self.rest = rest;
        Ok(*word)
    }

    fn bytes(&mut self) -> Result<&'a [u8], Malformed> {
        let len = u32::from_ne_bytes(self.word()?) as usize;
        let (padded, rest) = len
            .checked_next_multiple_of(4)
            .and_then(|padded| self.rest.split_at_checked(padded))
            .ok_or(Malformed("a message shorter than its arguments"))?;
        self.rest = rest;
        Ok(&padded[..len])
    }
}

/// One argument on the wire.
pub trait Argument: Sized {
    /// Its kind.
    const KIND: ArgKind;

    /// Reads it.
    ///
    /// # Errors
    ///
    /// `Malformed` where the bytes are not one.
    fn read(from: &mut Reader<'_>) -> Result<Self, Malformed>;

    /// Writes it at the end of `to`.
    fn write(&self, to: &mut Vec<u8>);

    /// The bytes it takes.
    fn size(&self) -> usize {
        4
    }
}

impl Argument for i32 {
    const KIND: ArgKind = ArgKind::Int;
    fn read(from: &mut Reader<'_>) -> Result<Self, Malformed> {
        from.word().map(Self::from_ne_bytes)
    }
    fn write(&self, to: &mut Vec<u8>) {
        to.extend_from_slice(&self.to_ne_bytes());
    }
}

impl Argument for u32 {
    const KIND: ArgKind = ArgKind::Uint;
    fn read(from: &mut Reader<'_>) -> Result<Self, Malformed> {
        from.word().map(Self::from_ne_bytes)
    }
    fn write(&self, to: &mut Vec<u8>) {
        to.extend_from_slice(&self.to_ne_bytes());
    }
}

impl Argument for Fixed {
    const KIND: ArgKind = ArgKind::Fixed;
    fn read(from: &mut Reader<'_>) -> Result<Self, Malformed> {
        i32::read(from).map(Self)
    }
    fn write(&self, to: &mut Vec<u8>) {
        self.0.write(to);
    }
}

impl Argument for Box<[u8]> {
    const KIND: ArgKind = ArgKind::Array;
    fn read(from: &mut Reader<'_>) -> Result<Self, Malformed> {
        from.bytes().map(Self::from)
    }
    fn write(&self, to: &mut Vec<u8>) {
        write_bytes(to, self, 0);
    }
    fn size(&self) -> usize {
        4 + self.len().next_multiple_of(4)
    }
}

/// A string's length on the wire counts its final NUL.
impl Argument for Box<str> {
    const KIND: ArgKind = ArgKind::String;
    fn read(from: &mut Reader<'_>) -> Result<Self, Malformed> {
        let [text @ .., 0] = from.bytes()? else {
            return Err(Malformed("a string with no end"));
        };
        str::from_utf8(text)
            .map(Self::from)
            .map_err(|_| Malformed("a string that is not UTF-8"))
    }
    fn write(&self, to: &mut Vec<u8>) {
        write_bytes(to, self.as_bytes(), 1);
    }
    fn size(&self) -> usize {
        4 + (self.len() + 1).next_multiple_of(4)
    }
}

/// Writes a length, `bytes`, `nul` zero bytes counted in the length, and the padding.
fn write_bytes(to: &mut Vec<u8>, bytes: &[u8], nul: usize) {
    let len = bytes.len() + nul;
    let word = u32::try_from(len).unwrap_or(u32::MAX);
    to.extend_from_slice(&word.to_ne_bytes());
    to.extend_from_slice(bytes);
    to.resize(to.len() + len.next_multiple_of(4) - bytes.len(), 0);
}

impl Argument for Option<ObjectId> {
    const KIND: ArgKind = ArgKind::ObjectOrNull;
    fn read(from: &mut Reader<'_>) -> Result<Self, Malformed> {
        u32::read(from).map(ObjectId::new)
    }
    fn write(&self, to: &mut Vec<u8>) {
        self.map_or(0, ObjectId::get).write(to);
    }
}

impl Argument for ObjectId {
    const KIND: ArgKind = ArgKind::Object;
    fn read(from: &mut Reader<'_>) -> Result<Self, Malformed> {
        Option::read(from)?.ok_or(Malformed("object 0 where one must be named"))
    }
    fn write(&self, to: &mut Vec<u8>) {
        self.get().write(to);
    }
}

impl Argument for NewId {
    const KIND: ArgKind = ArgKind::NewId;
    fn read(from: &mut Reader<'_>) -> Result<Self, Malformed> {
        ObjectId::read(from).map(Self)
    }
    fn write(&self, to: &mut Vec<u8>) {
        self.0.write(to);
    }
}

impl Argument for Bound {
    const KIND: ArgKind = ArgKind::Bound;
    fn read(from: &mut Reader<'_>) -> Result<Self, Malformed> {
        Ok(Self {
            interface: Argument::read(from)?,
            version: Argument::read(from)?,
            id: Argument::read(from)?,
        })
    }
    fn write(&self, to: &mut Vec<u8>) {
        self.interface.write(to);
        self.version.write(to);
        self.id.write(to);
    }
    fn size(&self) -> usize {
        self.interface.size() + 8
    }
}

impl Argument for Fd {
    const KIND: ArgKind = ArgKind::Fd;
    fn read(_: &mut Reader<'_>) -> Result<Self, Malformed> {
        Ok(Self)
    }
    fn write(&self, _: &mut Vec<u8>) {}
    fn size(&self) -> usize {
        0
    }
}

/// A message this crate can read and write: an interface's `Request` or `Event`.
pub trait Wire: Sized {
    /// The interface.
    const INTERFACE: &'static Interface;

    /// Reads message `opcode`'s arguments.
    ///
    /// # Errors
    ///
    /// `Malformed` for an opcode not declared, and for bytes that are not its arguments.
    fn read(opcode: u16, body: &[u8]) -> Result<Self, Malformed>;

    /// Writes it, header included, as a message about `object`, at the end of `to`.
    fn write(&self, object: ObjectId, to: &mut Vec<u8>);

    /// The bytes it takes, header included.
    fn size(&self) -> usize;
}

/// Writes a header whose length is filled in by [`end`].
fn begin(object: ObjectId, opcode: u16, to: &mut Vec<u8>) -> usize {
    let at = to.len();
    object.write(to);
    u32::from(opcode).write(to);
    at
}

/// Fills in the length of the message that begins at `at`.
fn end(at: usize, to: &mut [u8]) {
    let len = u16::try_from(to.len() - at).unwrap_or(u16::MAX);
    to[at + 6..at + 8].copy_from_slice(&len.to_ne_bytes());
}

#[cfg(test)]
mod tests;
