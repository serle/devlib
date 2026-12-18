//! Memory domains on the installed library: the system domain is there from the load, a
//! domain made joins the process's list with a copy of its context and its name, is found
//! by that name, and leaves the list when destroyed. A domain of the program's own answers
//! each translation through its `Translate`: the iova and keys of a range it registered, and
//! `-EINVAL` for one it did not.
//!
//! None of it needs the env layer, which is never started. Where SPDK is absent, the test
//! says so and passes.

#[expect(
    dead_code,
    reason = "each test file uses its own part of what they share"
)]
mod common;

use core::ffi::{CStr, c_void};
use core::ptr;

use common::spdk;
use devlib_spdk::{MemoryDomain, Translate, Translation, abi};

#[test]
fn a_domain_made_is_listed_by_its_name_with_a_copy_of_its_context_until_destroyed() {
    let Some(s) = spdk(&worldports_host::Host) else {
        return;
    };
    // SAFETY: (each call below) the library is loaded; every domain passed is live.
    let system = unsafe { s.spdk_memory_domain_get_system_domain() };
    assert!(!system.is_null());
    // SAFETY: as above.
    let kind = unsafe { s.spdk_memory_domain_get_dma_device_type(system) };
    assert_eq!(kind, abi::spdk_dma_device_type::TYPE_DMA);
    // SAFETY: as above.
    let name = unsafe { s.spdk_memory_domain_get_dma_device_id(system) };
    // SAFETY: the name is the domain's C string, good while the domain is.
    let name = unsafe { CStr::from_ptr(name) };
    assert_eq!(name, c"system");

    // An RDMA domain, whose context names a protection domain (any word: nothing reads it).
    let mut rdma = abi::spdk_memory_domain_rdma_ctx {
        size: size_of::<abi::spdk_memory_domain_rdma_ctx>(),
        ibv_pd: ptr::without_provenance_mut(0x5a50),
    };
    let mut ctx = abi::spdk_memory_domain_ctx {
        size: size_of::<abi::spdk_memory_domain_ctx>(),
        user_ctx: (&raw mut rdma).cast::<c_void>(),
        user_ctx_size: size_of::<abi::spdk_memory_domain_rdma_ctx>(),
    };
    let id = c"devlib-test-rdma";
    let mut domain = ptr::null_mut();
    let kind = abi::spdk_dma_device_type::TYPE_RDMA;
    // SAFETY: `domain` is valid for the write, `ctx` and its user context for their reads,
    // and `id` is a C string; every domain in the process has a name.
    let made =
        unsafe { s.spdk_memory_domain_create(&raw mut domain, kind, &raw mut ctx, id.as_ptr()) };
    assert_eq!(made, 0);
    assert!(!domain.is_null());
    // The context is a copy, held by the domain, not the caller's.
    // SAFETY: the domain is live.
    let held = unsafe { s.spdk_memory_domain_get_context(domain) };
    assert!(!held.is_null() && held != &raw mut ctx);
    // SAFETY: the copy is good while the domain is.
    let held = unsafe { held.read() };
    assert_eq!(held.size, size_of::<abi::spdk_memory_domain_ctx>());
    assert_eq!(
        held.user_ctx_size,
        size_of::<abi::spdk_memory_domain_rdma_ctx>()
    );
    // SAFETY: the domain is live.
    let its = unsafe { s.spdk_memory_domain_get_dma_device_type(domain) };
    assert_eq!(its, kind);
    // Found by its name, first, and after the system domain.
    // SAFETY: `id` is a C string, and every domain has a name.
    let first = unsafe { s.spdk_memory_domain_get_first(id.as_ptr()) };
    // SAFETY: as above; the system domain is live.
    let next = unsafe { s.spdk_memory_domain_get_next(system, id.as_ptr()) };
    assert_eq!((first, next), (domain, domain));
    // SAFETY: the domain was made above, nothing holds it, and it is not used again.
    unsafe { s.spdk_memory_domain_destroy(domain) };
    // SAFETY: as above.
    assert!(unsafe { s.spdk_memory_domain_get_first(id.as_ptr()) }.is_null());
    // A null domain asks for nothing to be made.
    let kind = abi::spdk_dma_device_type::TYPE_DMA;
    // SAFETY: a null `domain` is refused before anything is read.
    let refused =
        unsafe { s.spdk_memory_domain_create(ptr::null_mut(), kind, ptr::null_mut(), id.as_ptr()) };
    assert_eq!(refused, -libc::EINVAL);
    a_domain_of_its_own_translates_only_what_its_translator_registered(&s);
}

/// The ranges a test registered: one, at a buffer of its own.
struct Registered {
    at: usize,
    len: usize,
}

// SAFETY: it answers only the range registered, whose memory the test lends the I/O.
unsafe impl Translate for Registered {
    fn translate(&self, addr: ptr::NonNull<u8>, len: usize) -> Option<Translation> {
        let offset = addr.as_ptr().addr().checked_sub(self.at)?;
        (offset.checked_add(len)? <= self.len).then_some(Translation {
            iova: 0x1_0000_0000 + offset as u64,
            lkey: 0x11,
            rkey: 0x22,
        })
    }
}

/// The translation of a domain of the program's own: run inside the one test, since the
/// library is resolved once in a process.
fn a_domain_of_its_own_translates_only_what_its_translator_registered(
    s: &common::Bound<worldports_host::Host>,
) {
    let buffer = vec![0_u8; 8192];
    let at = buffer.as_ptr().addr();
    let pd = ptr::without_provenance_mut(0x5a50);
    let id = c"devlib-test-translate";
    // SAFETY: nothing reads the protection domain: no I/O goes through this domain, whose last
    // count is dropped at the end of the test.
    let domain =
        unsafe { MemoryDomain::new(s, pd, id, Registered { at, len: 8192 }) }.expect("a domain");
    // SAFETY: the library is loaded.
    let system = unsafe { s.spdk_memory_domain_get_system_domain() };
    let ask = |addr: *const u8, len: usize| {
        let mut result = abi::spdk_memory_domain_translation_result {
            size: size_of::<abi::spdk_memory_domain_translation_result>(),
            ..Default::default()
        };
        // SAFETY: both domains are live; the context is the domain's own; `result` is valid
        // and its size set.
        let code = unsafe {
            s.spdk_memory_domain_translate_data(
                domain.as_ptr(),
                domain.context(),
                system,
                ptr::null_mut(),
                addr.cast_mut().cast(),
                len,
                &raw mut result,
            )
        };
        (code, result)
    };
    let (code, inside) = ask(buffer[4096..].as_ptr(), 512);
    assert_eq!(code, 0);
    assert_eq!(
        (
            inside.iov_count,
            inside.iov.iov_base.addr(),
            inside.iov.iov_len
        ),
        (1, 0x1_0000_1000, 512)
    );
    assert_eq!(
        (inside.rdma.lkey, inside.rdma.rkey, inside.dst_domain),
        (0x11, 0x22, system)
    );
    // Past the range, or another buffer: refused, and nothing written.
    let (code, past) = ask(buffer[8000..].as_ptr(), 512);
    assert_eq!((code, past.iov_count), (-libc::EINVAL, 0));
    let other = [0_u8; 64];
    assert_eq!(ask(other.as_ptr(), 64).0, -libc::EINVAL);
    // The system domain has no translation.
    let mut result = abi::spdk_memory_domain_translation_result {
        size: size_of::<abi::spdk_memory_domain_translation_result>(),
        ..Default::default()
    };
    // SAFETY: as above.
    let none = unsafe {
        s.spdk_memory_domain_translate_data(
            system,
            ptr::null_mut(),
            domain.as_ptr(),
            ptr::null_mut(),
            buffer.as_ptr().cast_mut().cast(),
            64,
            &raw mut result,
        )
    };
    assert_eq!(none, -libc::ENOTSUP);
    // Counted: a clone keeps the domain listed; the last count destroys it.
    let kept = domain.clone();
    drop(domain);
    // SAFETY: `id` is a C string, and every domain has a name.
    assert!(!unsafe { s.spdk_memory_domain_get_first(id.as_ptr()) }.is_null());
    drop(kept);
    // SAFETY: as above.
    assert!(unsafe { s.spdk_memory_domain_get_first(id.as_ptr()) }.is_null());
}
