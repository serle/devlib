//! A map of a loaded object, borrowed: [`Map`], and [`XskMap`], the view of one that holds
//! `AF_XDP` sockets.

use core::fmt;
use core::marker::PhantomData;
use core::ptr::NonNull;
use std::os::fd::{AsFd, AsRawFd};

use devlib::Binds;
use worldports::{Call, Net, World};

use crate::abi;
use crate::catalogue::{Bound, bpf_map__delete_elem, bpf_map__lookup_elem, bpf_map__update_elem};
use crate::error::{CallError, MapError};

/// A map of a loaded object, borrowed, with its kind, sizes and length as they were when it
/// was found.
///
/// A key and a value are bytes, as the kernel holds them: a number is in the machine's byte
/// order (`7u32.to_ne_bytes()`). A slice of another length than the map's is refused by
/// libbpf with `EINVAL`, before the kernel is asked.
///
/// It is a handle and four numbers, so it is `Copy`; it borrows its
/// [`Object`](crate::Object), and is neither `Send` nor `Sync`, as the object is not shared.
#[derive(Clone, Copy)]
pub struct Map<'o> {
    pub(crate) raw: NonNull<abi::bpf_map>,
    pub(crate) kind: abi::bpf_map_type,
    pub(crate) key_size: u32,
    pub(crate) value_size: u32,
    pub(crate) max_entries: u32,
    pub(crate) object: PhantomData<&'o abi::bpf_object>,
}

impl Map<'_> {
    /// The raw map, never null, for the calls not wrapped here.
    #[must_use]
    pub const fn as_ptr(&self) -> *mut abi::bpf_map {
        self.raw.as_ptr()
    }

    /// The map's kind.
    #[must_use]
    pub const fn kind(&self) -> abi::bpf_map_type {
        self.kind
    }

    /// The size of a key, in bytes; 0 for a ring buffer, which has none.
    #[must_use]
    pub const fn key_size(&self) -> u32 {
        self.key_size
    }

    /// The size of a value, in bytes; 0 for a ring buffer.
    #[must_use]
    pub const fn value_size(&self) -> u32 {
        self.value_size
    }

    /// The map's length: its entries, or for a ring buffer its bytes.
    #[must_use]
    pub const fn max_entries(&self) -> u32 {
        self.max_entries
    }

    /// Writes one entry. `flags` is [`abi::BPF_ANY`], [`abi::BPF_NOEXIST`] or
    /// [`abi::BPF_EXIST`].
    ///
    /// # Errors
    ///
    /// libbpf's or the kernel's code: `EINVAL` for a slice of the wrong length or unknown
    /// flags; `E2BIG` for a key past an array's end or a full hash map; `EEXIST` and `ENOENT`
    /// for an entry the flags did not expect.
    #[track_caller]
    pub fn update<W: World, T>(
        &self,
        lib: &Bound<W, T>,
        key: &[u8],
        value: &[u8],
        flags: u64,
    ) -> Result<(), MapError>
    where
        T: Binds<bpf_map__update_elem>,
    {
        // SAFETY: the map is live, as its object is borrowed; both slices are valid for
        // reads of the lengths given.
        let answer = unsafe {
            lib.bpf_map__update_elem(
                self.raw.as_ptr(),
                key.as_ptr().cast(),
                key.len(),
                value.as_ptr().cast(),
                value.len(),
                flags,
            )
        };
        if answer < 0 {
            return Err(CallError::negated(bpf_map__update_elem::ENTRY, answer).into());
        }
        Ok(())
    }

    /// Reads one entry into `value`, and answers whether the map has the key: `false` leaves
    /// `value` as it was.
    ///
    /// # Errors
    ///
    /// libbpf's or the kernel's code: `EINVAL` for a slice of the wrong length; `EOPNOTSUPP`
    /// for a socket map, which a process cannot read.
    #[track_caller]
    pub fn lookup<W: World, T>(
        &self,
        lib: &Bound<W, T>,
        key: &[u8],
        value: &mut [u8],
    ) -> Result<bool, MapError>
    where
        T: Binds<bpf_map__lookup_elem>,
    {
        // SAFETY: the map is live; the key is valid for reads and the value for writes of
        // the lengths given, which libbpf checks against the map before the kernel writes.
        let answer = unsafe {
            lib.bpf_map__lookup_elem(
                self.raw.as_ptr(),
                key.as_ptr().cast(),
                key.len(),
                value.as_mut_ptr().cast(),
                value.len(),
                0,
            )
        };
        found(bpf_map__lookup_elem::ENTRY, answer)
    }

    /// Deletes one entry, and answers whether the map had the key.
    ///
    /// # Errors
    ///
    /// libbpf's or the kernel's code: `EINVAL` for a slice of the wrong length, and for an
    /// array, whose slots cannot be deleted.
    #[track_caller]
    pub fn delete<W: World, T>(&self, lib: &Bound<W, T>, key: &[u8]) -> Result<bool, MapError>
    where
        T: Binds<bpf_map__delete_elem>,
    {
        // SAFETY: the map is live, and the key is valid for reads of the length given.
        let answer = unsafe {
            lib.bpf_map__delete_elem(self.raw.as_ptr(), key.as_ptr().cast(), key.len(), 0)
        };
        found(bpf_map__delete_elem::ENTRY, answer)
    }
}

/// A read's or a delete's answer: done, no such key, or a failure.
fn found(entry: &'static str, answer: i32) -> Result<bool, MapError> {
    if answer >= 0 {
        Ok(true)
    } else if answer == -devlib::errno::ENOENT.get() {
        Ok(false)
    } else {
        Err(CallError::negated(entry, answer).into())
    }
}

impl fmt::Debug for Map<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Map")
            .field("raw", &self.raw)
            .field("kind", &self.kind)
            .field("key_size", &self.key_size)
            .field("value_size", &self.value_size)
            .field("max_entries", &self.max_entries)
            .finish()
    }
}

/// A map of `AF_XDP` sockets, borrowed: a slot per receive queue, which a program redirects
/// a frame to with `bpf_redirect_map`.
///
/// Made only by [`Object::xsk_map`](crate::Object::xsk_map), which checks the map's kind and
/// that its keys and values are four bytes: a socket cannot be put into any other map through
/// this type.
///
/// The kernel takes its own reference to a socket put here and drops it when the slot is
/// cleared, the socket is closed, or the map goes: neither order is forced.
#[derive(Clone, Copy)]
pub struct XskMap<'o> {
    map: Map<'o>,
}

impl<'o> XskMap<'o> {
    /// The view of `map`, or why it is none.
    pub(crate) fn of(map: Map<'o>) -> Result<Self, MapError> {
        if map.kind != abi::bpf_map_type::XSKMAP || map.key_size != 4 || map.value_size != 4 {
            return Err(MapError::NotSocketMap {
                kind: map.kind,
                key_size: map.key_size,
                value_size: map.value_size,
            });
        }
        Ok(Self { map })
    }

    /// The map itself: its length is how many queues it has slots for.
    #[must_use]
    pub const fn as_map(&self) -> Map<'o> {
        self.map
    }

    /// Puts `socket` in the slot of `queue`, replacing what was there: frames the program
    /// redirects to that slot arrive on the socket's receive ring from then on.
    ///
    /// `socket` is an `AF_XDP` socket bound to that queue of the interface the program is
    /// attached to: either half of the pair `worldports`' `Net::xdp_bind` answers. Code
    /// generic over a world asks for [`ShareXdpSockets`], whose sockets can be given here.
    ///
    /// # Errors
    ///
    /// The kernel's code: `E2BIG` for a queue past the map's length; `EOPNOTSUPP` for a
    /// socket that is no `AF_XDP` socket, or one not yet bound; `ENOTSOCK` and `EBADF` for a
    /// descriptor that is no socket.
    #[track_caller]
    pub fn set<W: World, T>(
        &self,
        lib: &Bound<W, T>,
        queue: u32,
        socket: &impl AsFd,
    ) -> Result<(), MapError>
    where
        T: Binds<bpf_map__update_elem>,
    {
        let descriptor = socket.as_fd().as_raw_fd();
        self.map.update(
            lib,
            &queue.to_ne_bytes(),
            &descriptor.to_ne_bytes(),
            abi::BPF_ANY,
        )
    }

    /// Empties the slot of `queue`: frames redirected to it are passed on as the program's
    /// redirect call says. An empty slot is not an error.
    ///
    /// # Errors
    ///
    /// The kernel's code: `EINVAL` for a queue past the map's length.
    #[track_caller]
    pub fn clear<W: World, T>(&self, lib: &Bound<W, T>, queue: u32) -> Result<(), MapError>
    where
        T: Binds<bpf_map__delete_elem>,
    {
        self.map.delete(lib, &queue.to_ne_bytes()).map(|_| ())
    }
}

/// A world whose `AF_XDP` sockets have a real descriptor, so one can go in a map.
///
/// Code generic over a world asks for it to call [`XskMap::set`]. It is not implemented by
/// hand: it names the bounds on a world's own types, and every world that has them is one.
///
/// ```
/// use devlib::Binds;
/// use devlib_bpf::{Bound, MapError, ShareXdpSockets, XskMap, bpf_map__update_elem};
/// use worldports::XdpRxOf;
///
/// fn steer<W: ShareXdpSockets, T: Binds<bpf_map__update_elem>>(
///     lib: &Bound<W, T>, xsks: &XskMap<'_>, queue: u32, socket: &XdpRxOf<W>,
/// ) -> Result<(), MapError> {
///     xsks.set(lib, queue, socket)
/// }
/// ```
pub trait ShareXdpSockets: World<Net: Net<XdpRx: AsFd, XdpTx: AsFd>> {}

impl<W> ShareXdpSockets for W where W: World<Net: Net<XdpRx: AsFd, XdpTx: AsFd>> {}

impl fmt::Debug for XskMap<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("XskMap").field("map", &self.map).finish()
    }
}

#[cfg(test)]
mod tests {
    use core::marker::PhantomData;
    use core::ptr::NonNull;

    use super::{Map, XskMap, found};
    use crate::abi;
    use crate::error::MapError;

    fn map(kind: abi::bpf_map_type, key_size: u32, value_size: u32) -> Map<'static> {
        Map {
            raw: NonNull::dangling(),
            kind,
            key_size,
            value_size,
            max_entries: 64,
            object: PhantomData,
        }
    }

    #[test]
    fn only_a_socket_map_of_four_byte_keys_and_values_is_viewed_as_one() {
        let xsks = XskMap::of(map(abi::bpf_map_type::XSKMAP, 4, 4)).expect("a socket map");
        assert_eq!(xsks.as_map().max_entries(), 64);
        for other in [
            map(abi::bpf_map_type::ARRAY, 4, 4),
            map(abi::bpf_map_type::XSKMAP, 8, 4),
            map(abi::bpf_map_type::XSKMAP, 4, 8),
            map(abi::bpf_map_type::RINGBUF, 0, 0),
        ] {
            assert!(matches!(
                XskMap::of(other),
                Err(MapError::NotSocketMap { kind, key_size, value_size })
                    if (kind, key_size, value_size)
                        == (other.kind(), other.key_size(), other.value_size())
            ));
        }
    }

    #[test]
    fn a_missing_key_is_an_answer_and_any_other_code_a_failure() {
        assert!(matches!(found("e", 0), Ok(true)));
        assert!(matches!(found("e", -2), Ok(false)));
        let refused = found("bpf.bpf_map__delete_elem", -22).expect_err("EINVAL");
        assert_eq!(
            refused.error().and_then(std::io::Error::raw_os_error),
            Some(22)
        );
    }
}
