//! What a submit lends: [`IoBuffer`], the memory of a read or a write, [`Tagged`], one with
//! the program's word beside it, and [`Blocks`], where on the device it goes.

use core::ffi::c_void;

use worldports::{Booked, World};

use crate::abi;
use crate::dma::Dma;

/// Memory a device may be given, as the value a submit lends: the storage family's seam
/// for a part of a caller's block, booked while it is out.
///
/// A submit takes the value itself, not a pointer into it: the value is the device's until
/// the completion hands it back, and nothing else can reach the memory in between. A read or
/// a write marks it posted once the queue holds it, before the library is called, and unmarks
/// it if the library refuses ([`Booked`]); the completion hands it back still marked, for its
/// owner to settle.
///
/// # Safety
///
/// `as_mut_ptr` answers memory a device may be given (the env layer's, or inside a
/// registered range), valid for `len` bytes, and the memory stays where it is while the
/// value is moved: it is no part of the value itself.
pub unsafe trait IoBuffer: Booked {
    /// Where the memory is.
    fn as_mut_ptr(&mut self) -> *mut c_void;
    /// How many bytes it is.
    fn len(&self) -> usize;
    /// Whether it is no bytes at all.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

// SAFETY: a `Dma` is its own owner's: no block books it, so there is nothing to mark.
unsafe impl<W: World> Booked for Dma<W> {
    fn mark_posted(&mut self) {}
    fn unpost(&mut self) {}
}

// SAFETY: the env layer's memory, on the heap it keeps: the value holds its address.
unsafe impl<W: World> IoBuffer for Dma<W> {
    fn as_mut_ptr(&mut self) -> *mut c_void {
        Dma::as_mut_ptr(self)
    }
    fn len(&self) -> usize {
        Dma::len(self)
    }
}

/// A buffer with a word of the program's beside it, lent and handed back together: the word
/// says what the buffer was for when its completion comes.
#[derive(Debug)]
pub struct Tagged<P, K> {
    /// The buffer a request names.
    pub part: P,
    /// The program's own word.
    pub tag: K,
}

// SAFETY: as the part's: the tag is the program's own word.
unsafe impl<P: Booked, K> Booked for Tagged<P, K> {
    fn mark_posted(&mut self) {
        self.part.mark_posted();
    }
    fn unpost(&mut self) {
        self.part.unpost();
    }
}

// SAFETY: as the part's: the tag is no part of the memory.
unsafe impl<P: IoBuffer, K> IoBuffer for Tagged<P, K> {
    fn as_mut_ptr(&mut self) -> *mut c_void {
        self.part.as_mut_ptr()
    }
    fn len(&self) -> usize {
        self.part.len()
    }
}

/// The blocks of one read or write on a namespace.
#[derive(Clone, Copy, Debug)]
pub struct Blocks {
    /// The namespace, of the pair's controller.
    pub ns: *mut abi::spdk_nvme_ns,
    /// The first block.
    pub lba: u64,
    /// How many blocks.
    pub count: u32,
    /// The command's flags (`SPDK_NVME_IO_FLAGS_*`), 0 for none.
    pub flags: u32,
}

/// The blocks of one request on a bdev.
#[derive(Clone, Copy, Debug)]
pub struct Span {
    /// The first block.
    pub offset: u64,
    /// How many blocks.
    pub count: u64,
}
