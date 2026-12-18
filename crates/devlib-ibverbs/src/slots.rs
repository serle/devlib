//! Where an open device keeps its functions: the two tables the catalogue's slots are read
//! from, found as the header's inline functions find them.

use core::mem::{offset_of, size_of};
use core::ptr::NonNull;

use crate::abi::{ibv_context, ibv_context_ops, ibv_dm, verbs_context};

/// The provider's data-path functions, which every open device holds in itself.
///
/// # Safety
///
/// `context` is an open device, or null.
pub(crate) unsafe fn ops(
    context: *mut ibv_context,
    _offset: usize,
) -> Option<NonNull<ibv_context_ops>> {
    // A null handle is no device, as the core's own lookup for a device says.
    let context = NonNull::new(context)?.as_ptr();
    // SAFETY: the context is live, and the projection stays inside it.
    NonNull::new(unsafe { &raw mut (*context).ops })
}

/// Device memory's own copy functions, which the allocation holds in itself.
///
/// # Safety
///
/// `dm` is live device memory, or null.
pub(crate) unsafe fn dm(dm: *mut ibv_dm, _offset: usize) -> Option<NonNull<ibv_dm>> {
    NonNull::new(dm)
}

/// Where the structure `context` ends would start, if the library's copy of it reaches the
/// field at `offset`: the header's `verbs_get_ctx_op`, less its test of the field itself.
///
/// The structure grows at its front, so the library's own may be shorter than
/// [`verbs_context`] as this crate has it. What is answered then lies before what the library
/// allocated: it is an address to measure a field's distance from, with wrapping arithmetic,
/// and never a place to read as a whole. Only the fields from `offset` on are the library's
/// memory.
///
/// # Safety
///
/// `context` is an open device, or null, and `offset` is a field's offset in
/// [`verbs_context`].
pub(crate) unsafe fn extended(
    context: *mut ibv_context,
    offset: usize,
) -> Option<NonNull<verbs_context>> {
    let context = NonNull::new(context)?.as_ptr();
    // SAFETY: the context is live, and the projection stays inside it.
    let marker = unsafe { &raw const (*context).abi_compat };
    // SAFETY: the field is the live context's.
    let marker = unsafe { marker.read() };
    // All ones says the context is the last field of a `verbs_context`.
    if marker.addr() != usize::MAX {
        return None;
    }
    // The word that says how far back the library's structure reaches, by its distance from
    // the context: every extended context has it, whatever its length.
    let back = offset_of!(verbs_context, context) - offset_of!(verbs_context, sz);
    // SAFETY: the word is the one before the context, inside what the library allocated.
    let reaches = unsafe { context.byte_sub(back) }.cast::<usize>();
    // SAFETY: every extended context has the word, aligned as the structure is.
    let reaches = unsafe { reaches.read() };
    if reaches < size_of::<verbs_context>() - offset {
        return None;
    }
    NonNull::new(
        context
            .wrapping_byte_sub(offset_of!(verbs_context, context))
            .cast::<verbs_context>(),
    )
}

#[cfg(test)]
mod tests {
    use core::mem::offset_of;
    use core::ptr;

    use devlib::__private::ReadFor;

    use super::{extended, ops};
    use crate::abi::{ibv_context, ibv_port_attr, verbs_context};

    /// A zeroed `verbs_context` on the heap, held by the one pointer every other is made
    /// from, and freed when dropped.
    struct Whole(*mut verbs_context);

    impl Whole {
        /// The whole structure, read.
        fn read(&self) -> verbs_context {
            // SAFETY: the structure is live until this is dropped, and nothing writes it.
            unsafe { self.0.read() }
        }
    }

    impl Drop for Whole {
        fn drop(&mut self) {
            // SAFETY: the pointer came from `Box::into_raw` in `fixture`, and is freed once.
            drop(unsafe { Box::from_raw(self.0) });
        }
    }

    /// A `verbs_context` whose library reaches back `sz` bytes, and its context.
    fn fixture(sz: usize, marker: usize) -> (Whole, *mut ibv_context) {
        let mut whole = Box::<verbs_context>::default();
        whole.sz = sz;
        whole.context.abi_compat = ptr::without_provenance_mut(marker);
        let whole = Box::into_raw(whole);
        // The context is the structure's last field: a pointer to it made from the whole's,
        // so that stepping back from it stays inside what it may reach.
        let context = whole
            .wrapping_byte_add(offset_of!(verbs_context, context))
            .cast::<ibv_context>();
        (Whole(whole), context)
    }

    #[test]
    fn a_null_handle_has_no_table() {
        // SAFETY: (both) a null handle is refused before anything is read.
        assert!(unsafe { ops(ptr::null_mut(), 0) }.is_none());
        // SAFETY: as above.
        assert!(unsafe { extended(ptr::null_mut(), 0) }.is_none());
    }

    #[test]
    fn the_data_path_is_inside_the_context() {
        let (whole, context) = fixture(0, 0);
        // SAFETY: the context is the fixture's, live until the end of the test.
        let table = unsafe { ops(context, 0) }.expect("every context has its ops");
        let ops_at = offset_of!(verbs_context, context) + offset_of!(ibv_context, ops);
        assert_eq!(table.as_ptr().addr(), whole.0.addr() + ops_at);
    }

    #[test]
    fn a_field_is_reached_only_where_the_library_has_it() {
        let at = offset_of!(verbs_context, query_port);
        let from_end = size_of::<verbs_context>() - at;
        // A context of the first ABI ends no structure.
        let (_whole, context) = fixture(from_end, 0);
        // SAFETY: (each call) the context is the fixture's, live until the end of the test.
        assert!(unsafe { extended(context, at) }.is_none());
        // A library whose structure stops short of the field.
        let (_whole, context) = fixture(from_end - 8, usize::MAX);
        // SAFETY: as above.
        assert!(unsafe { extended(context, at) }.is_none());
        // A library whose structure reaches exactly the field.
        let (whole, context) = fixture(from_end, usize::MAX);
        // SAFETY: as above.
        let found = unsafe { extended(context, at) }.expect("the field is the library's");
        assert_eq!(found.as_ptr().addr(), whole.0.addr());
        assert!(whole.read().query_port.is_none());
    }

    /// What a provider's `query_port` would be: it answers 7 and touches nothing.
    unsafe extern "C" fn query_port(
        _: *mut ibv_context,
        _: u8,
        _: *mut ibv_port_attr,
        _: usize,
    ) -> core::ffi::c_int {
        7
    }

    /// The extended context of an older library: its structure starts at `query_port`, so it
    /// is shorter than this crate's and the start of this crate's lies before the allocation.
    ///
    /// Held by the one pointer every other is made from, and freed when dropped.
    struct Short {
        memory: *mut [u64],
        context: *mut ibv_context,
    }

    impl Drop for Short {
        fn drop(&mut self) {
            // SAFETY: the pointer came from `Box::into_raw` in `short`, and is freed once.
            drop(unsafe { Box::from_raw(self.memory) });
        }
    }

    fn short() -> Short {
        let at = offset_of!(verbs_context, query_port);
        let len = size_of::<verbs_context>() - at;
        let memory = Box::into_raw(vec![0_u64; len / 8].into_boxed_slice());
        // Every field is reached from this one pointer, a word at a time.
        let base = memory.cast::<u64>();
        // SAFETY: the offset is inside the allocation.
        let sz = unsafe { base.byte_add(offset_of!(verbs_context, sz) - at) }.cast::<usize>();
        // SAFETY: the word is the allocation's, aligned as the structure's own is.
        unsafe { sz.write(len) };
        let slot = base.cast::<Option<<crate::query_port as devlib::Catalogued>::Raw>>();
        // SAFETY: the structure's first word here is the field `query_port`.
        unsafe { slot.write(Some(query_port)) };
        // SAFETY: inside the allocation.
        let context =
            unsafe { base.byte_add(offset_of!(verbs_context, context) - at) }.cast::<ibv_context>();
        // SAFETY: the context is inside the allocation, and the projection inside it.
        let marker = unsafe { &raw mut (*context).abi_compat };
        // SAFETY: nothing else reads or writes the field.
        unsafe { marker.write(ptr::without_provenance_mut(usize::MAX)) };
        Short { memory, context }
    }

    #[test]
    fn a_field_of_a_shorter_library_is_read_without_a_place_before_its_memory() {
        let at = offset_of!(verbs_context, query_port);
        let theirs = short();
        // SAFETY: (each call) the context is the fixture's, live until the end of the test.
        let whole = unsafe { extended(theirs.context, at) }.expect("the library has the field");
        // Where this crate's structure would start is before the library's memory.
        assert!(whole.as_ptr().addr() < theirs.memory.addr());
        // A field the library's structure does not reach is not read.
        let before = offset_of!(verbs_context, alloc_dmah);
        // SAFETY: as above.
        assert!(unsafe { extended(theirs.context, before) }.is_none());
        // The reader the catalogue writes for the slot: the field itself, and nothing before.
        // SAFETY: the context is the fixture's, and the slot holds the function written.
        let read = unsafe {
            <crate::query_port as ReadFor<*mut ibv_context>>::__read_for(theirs.context, None)
        }
        .expect("the slot is filled");
        // SAFETY: the function reads none of its arguments.
        assert_eq!(unsafe { read(theirs.context, 1, ptr::null_mut(), 0) }, 7);
    }

    #[test]
    fn the_readers_the_catalogue_writes_read_each_slot_of_a_whole_context() {
        let (whole, context) = fixture(size_of::<verbs_context>(), usize::MAX);
        // SAFETY: the fixture's structure is live, and the projection stays inside it.
        let slot = unsafe { &raw mut (*whole.0).query_port };
        // SAFETY: nothing has read the field yet.
        unsafe { slot.write(Some(query_port)) };
        // SAFETY: (each) the context is the fixture's, live until the end of the test.
        let read =
            unsafe { <crate::query_port as ReadFor<*mut ibv_context>>::__read_for(context, None) };
        let read = read.expect("the slot is filled");
        // SAFETY: the function reads none of its arguments.
        assert_eq!(unsafe { read(context, 1, ptr::null_mut(), 0) }, 7);
        // A slot the provider left null is no entry.
        // SAFETY: the context is the fixture's, live until the end of the test.
        let send =
            unsafe { <crate::post_send as ReadFor<*mut ibv_context>>::__read_for(context, None) };
        // SAFETY: as above.
        let poll =
            unsafe { <crate::poll_cq as ReadFor<*mut ibv_context>>::__read_for(context, None) };
        assert!(send.is_none() && poll.is_none());
    }
}
