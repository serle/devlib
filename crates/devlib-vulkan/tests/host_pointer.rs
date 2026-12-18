//! Host pages imported as memory, on every device that offers `VK_EXT_external_memory_host`:
//! anonymous pages at the device's alignment import as a cached type; a misaligned address or
//! length is refused `Misaligned` before any call (the driver does not check).

mod common;

use core::ptr::NonNull;

use devlib_vulkan::{Caching, HostImport, Memory, Refusal};

/// Anonymous pages, unmapped when dropped.
struct Pages {
    at: NonNull<u8>,
    len: usize,
}

impl Pages {
    fn new(len: usize) -> Self {
        // SAFETY: a fresh private anonymous mapping; nothing else is affected.
        let at = unsafe {
            libc::mmap(
                core::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_POPULATE,
                -1,
                0,
            )
        };
        assert_ne!(at, libc::MAP_FAILED, "mmap");
        Self {
            at: NonNull::new(at.cast()).expect("mapped"),
            len,
        }
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        // SAFETY: the mapping is this value's, and every import of it was freed first.
        unsafe { libc::munmap(self.at.as_ptr().cast(), self.len) };
    }
}

#[test]
fn host_pages_import_as_a_cached_type_and_misalignment_is_refused_first() {
    let Some(instance) = common::instance() else {
        return;
    };
    for device in common::devices(&instance) {
        let name = common::name(&device).to_owned();
        if !device.extensions().host_pointer {
            println!("host_pointer: {name} does not offer the extension");
            continue;
        }
        let alignment = device
            .physical()
            .facts()
            .min_imported_host_pointer_alignment;
        let align = usize::try_from(alignment).expect("small");
        let pages = Pages::new(4 * align);
        let len = 2 * alignment;

        let unaligned = HostImport {
            address: NonNull::new(pages.at.as_ptr().wrapping_add(64)).expect("not null"),
            len,
        };
        // SAFETY: refused before any call; the pages are anonymous and outlive the attempt.
        let refused = unsafe { Memory::import_host(&device, unaligned) }.expect_err("misaligned");
        assert_eq!(refused.error(), &Refusal::Misaligned { alignment });
        let short = HostImport {
            address: pages.at,
            len: alignment - 64,
        };
        // SAFETY: as above.
        let refused = unsafe { Memory::import_host(&device, short) }.expect_err("misaligned");
        assert_eq!(refused.error(), &Refusal::Misaligned { alignment });

        let spec = HostImport {
            address: pages.at,
            len,
        };
        // SAFETY: anonymous private pages, mapped until `pages` drops, after the import.
        let memory =
            unsafe { Memory::import_host(&device, spec) }.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            memory.caching(),
            Caching::Cached,
            "{name}: ordinary pages need a cached type"
        );
        assert_eq!(memory.len(), len);
        println!(
            "host_pointer: {name} imported {len} bytes as type {} at alignment {alignment}",
            memory.memory_type()
        );
        memory.free().expect("the last count");
        drop(pages);
    }
}
