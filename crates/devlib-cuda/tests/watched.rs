//! Memory CUDA writes, seen by another process while the writing goes on: device memory and
//! host memory (`VmmAllocation` at either place), exported as a descriptor, imported by a
//! second process on the device of the same UUID; and a memfd the GPU writes, sealed so that the
//! second process can only read it. And what an import answers that is told the
//! wrong length or given the wrong descriptor.

#![cfg(feature = "test_hw")]

use core::ffi::c_void;
use core::sync::atomic::{AtomicU32, Ordering};
use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};

use devlib::test_util::{Pictures, absent, watched_by, watching};
use devlib_cuda::{Context, Location, Shareable, VmmAllocation, VmmSpec, abi};
use worldports::{
    Clock, DescriptorKind, Fs, IntoOwnedFd, MapFlags, Mapping, MemfdFlags, OpaqueFd, Os, Prot,
    Seals, World,
};
use worldports_host::Host;

#[devlib::table(library = devlib_cuda::Cuda, requires("watched:vmm" = devlib::Version::number(11070)))]
struct Share {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceGetUuid_v2: _,
    cuDevicePrimaryCtxRetain: _,
    cuDevicePrimaryCtxRelease_v2: _,
    cuCtxPushCurrent_v2: _,
    cuCtxPopCurrent_v2: _,
    cuMemGetAllocationGranularity: _,
    cuMemAddressReserve: _,
    cuMemAddressFree: _,
    cuMemCreate: _,
    cuMemRelease: _,
    cuMemMap: _,
    cuMemUnmap: _,
    cuMemSetAccess: _,
    cuMemExportToShareableHandle: _,
    cuMemImportFromShareableHandle: _,
    cuMemcpyHtoD_v2: _,
    cuMemcpyDtoH_v2: _,
    cuMemcpyDtoD_v2: _,
    cuCtxSynchronize: _,
    cuMemHostRegister_v2: _,
    cuMemHostUnregister: _,
    cuMemHostGetDevicePointer_v2: _,
}

type Gpu = devlib_cuda::Bound<Host, &'static Share>;

fn setup() -> Option<(Gpu, Context<Host>)> {
    // Another test of this process may be resolving the same table.
    let soon = Host.clock().now() + Duration::from_secs(10);
    let gpu = Share::resolve_by(&Host, soon).ok()?;
    let context = Context::primary(&gpu, 0).ok()?;
    Some((gpu, context))
}

/// `size` bytes, rounded up by the owner to the device's granularity.
fn memory(
    gpu: &Gpu,
    context: &Context<Host>,
    location: Location,
    size: usize,
) -> VmmAllocation<Host> {
    let spec = VmmSpec {
        size,
        location,
        exportable: true,
        rdma: false,
    };
    VmmAllocation::new(gpu, context, spec).unwrap_or_else(|e| panic!("{location:?}: {e}"))
}

#[test]
fn another_process_sees_the_writing_go_on() {
    let Some((gpu, context)) = setup() else {
        return absent("a CUDA device");
    };
    for location in [Location::Device, Location::HostNuma(0)] {
        let memory = memory(&gpu, &context, location, 1);
        let fd = memory.export_opaque_fd(&gpu).expect("exported");
        let fd: OwnedFd = fd
            .forget_label()
            .into_owned_fd()
            .expect("a real descriptor");
        // What the registry tells a watcher: which GPU, and the length the driver rounded to.
        assert!(
            memory.len() > 1,
            "{location:?}: the true length, not the one asked for"
        );
        let facts = format!("{} {}", context.uuid(), memory.len());
        let _current = context.current().expect("current");
        let mut words = vec![0_u32; memory.len() / 4];
        watched_by("the_watcher", fd, &facts, |picture| {
            words.fill(picture);
            let from = words.as_ptr().cast();
            // SAFETY: the allocation is mapped, and both hold its length.
            let code = unsafe { gpu.cuMemcpyHtoD_v2(memory.ptr(), from, memory.len()) };
            assert_eq!(code, abi::CUresult::SUCCESS);
        });
    }
}

#[test]
fn the_watcher() {
    let Some((fd, facts)) = watching() else {
        return;
    };
    let (gpu, context) = setup().expect("as in the writer");
    let (uuid, len) = facts.split_once(' ').expect("two facts");
    assert_eq!(context.uuid().to_string(), uuid, "the writer's GPU");
    let len: usize = len.parse().expect("a length");
    let fd = Host.os().adopt_fd(fd).expect("adopted");
    // SAFETY: the writer's export of a VMM allocation.
    let fd = unsafe { OpaqueFd::new(fd).label::<Shareable>() };
    // SAFETY: the writer says it is `len` bytes.
    let memory = unsafe { VmmAllocation::import_opaque_fd(&gpu, &context, &fd, len) };
    let memory = memory.expect("imported");
    let _current = context.current().expect("current");
    let (mut seen, mut words) = (Pictures::default(), vec![0_u32; len / 4]);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !seen.enough() {
        assert!(
            Instant::now() < deadline,
            "the writer stood still: {} pictures",
            seen.fresh
        );
        // SAFETY: both hold `len` bytes.
        let code = unsafe { gpu.cuMemcpyDtoH_v2(words.as_mut_ptr().cast(), memory.ptr(), len) };
        assert_eq!(code, abi::CUresult::SUCCESS);
        seen.look(&words);
    }
    println!(
        "watched: {} fresh pictures of {len} bytes, {} torn",
        seen.fresh, seen.torn
    );
}

/// The seals of a memfd others watch: this process's mapping still writes, and no new one can.
const WATCHED: Seals = Seals::FUTURE_WRITE
    .union(Seals::SHRINK)
    .union(Seals::GROW)
    .union(Seals::SEAL);

#[test]
fn another_process_sees_the_gpu_write_a_sealed_memfd() {
    let Some((gpu, context)) = setup() else {
        return absent("a CUDA device");
    };
    const LEN: usize = 2 << 20;
    let os = Host.os();
    let flags = MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING;
    let file = os.memfd_create(c"watched", flags).expect("a memfd");
    Host.fs().set_len(&file, LEN as u64).expect("its length");
    let map = os.mmap_file(&file, 0, LEN, Prot::READ_WRITE, MapFlags::SHARED);
    let map = map.expect("mapped");
    os.add_seals(&file, WATCHED).expect("sealed");
    let again = os.mmap_file(&file, 0, LEN, Prot::READ_WRITE, MapFlags::SHARED);
    assert!(again.is_err(), "no second writable mapping");

    // Registered after the seal: the pages are pinned through the mapping made before it.
    let _current = context.current().expect("current");
    let at = map.as_ptr().cast::<c_void>();
    // SAFETY: the mapping is `LEN` bytes of whole pages, and outlives the registration.
    let code = unsafe { gpu.cuMemHostRegister_v2(at, LEN, 0) };
    assert_eq!(code, abi::CUresult::SUCCESS);
    let mut to = 0;
    // SAFETY: `to` is valid for the store, and `at` was just registered.
    let code = unsafe { gpu.cuMemHostGetDevicePointer_v2(&raw mut to, at, 0) };
    assert_eq!(code, abi::CUresult::SUCCESS);
    let device = memory(&gpu, &context, Location::Device, LEN);
    let mut words = vec![0_u32; LEN / 4];
    let fd = file.into_owned_fd().expect("a real descriptor");
    watched_by("the_watcher_of_the_memfd", fd, "", |picture| {
        words.fill(picture);
        // SAFETY: the allocation is mapped, and both hold `LEN` bytes.
        let code = unsafe { gpu.cuMemcpyHtoD_v2(device.ptr(), words.as_ptr().cast(), LEN) };
        assert_eq!(code, abi::CUresult::SUCCESS);
        // SAFETY: both hold `LEN` bytes, and the registration lets the GPU write the second.
        let code = unsafe { gpu.cuMemcpyDtoD_v2(to, device.ptr(), LEN) };
        assert_eq!(code, abi::CUresult::SUCCESS);
        // SAFETY: the context is current.
        assert_eq!(unsafe { gpu.cuCtxSynchronize() }, abi::CUresult::SUCCESS);
    });
    // SAFETY: it was registered once, and the copies are done.
    let code = unsafe { gpu.cuMemHostUnregister(at) };
    assert_eq!(code, abi::CUresult::SUCCESS);
}

#[test]
fn the_watcher_of_the_memfd() {
    let Some((fd, _)) = watching() else {
        return;
    };
    let file = Host.os().adopt_fd(fd).expect("adopted");
    let DescriptorKind::Memfd { seals } = Host.os().descriptor_kind(&file).expect("its kind")
    else {
        panic!("not a memfd");
    };
    assert_eq!(seals, WATCHED);
    let len = usize::try_from(Host.fs().fstat(&file).expect("its length").len).expect("small");
    let map = Host
        .os()
        .mmap_file(&file, 0, len, Prot::READ, MapFlags::SHARED);
    let map = map.expect("mapped to read");
    #[expect(clippy::cast_ptr_alignment, reason = "a mapping begins at a page")]
    let words = map.as_ptr().cast::<AtomicU32>();
    // SAFETY: the mapping holds `len` bytes. Another process's GPU writes them meanwhile, so they
    // are read as atomics.
    let shared = unsafe { core::slice::from_raw_parts(words, len / 4) };
    let mut seen = Pictures::default();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !seen.enough() {
        assert!(Instant::now() < deadline, "the writer stood still");
        let words: Vec<u32> = shared
            .iter()
            .map(|word| word.load(Ordering::Relaxed))
            .collect();
        seen.look(&words);
    }
    println!(
        "watched: {} fresh pictures of a memfd, {} torn",
        seen.fresh, seen.torn
    );
}

#[test]
fn an_import_told_a_wrong_length_or_given_a_wrong_descriptor_is_refused() {
    let Some((gpu, context)) = setup() else {
        return absent("a CUDA device");
    };
    for location in [Location::Device, Location::HostNuma(0)] {
        let memory = memory(&gpu, &context, location, 3 << 20);
        let (fd, len) = (
            memory.export_opaque_fd(&gpu).expect("exported"),
            memory.len(),
        );
        assert_eq!(len, 4 << 20, "rounded to whole pages of the GPU");
        for told in [len * 2, len / 2, len + 4096, len - 4096] {
            // SAFETY: nothing reads or writes through the import: only the driver's answer to
            // the length is looked at.
            let import = unsafe { VmmAllocation::import_opaque_fd(&gpu, &context, &fd, told) };
            let refused = import.map(drop);
            assert!(refused.is_err(), "{location:?}: {len} bytes told as {told}");
        }
        // SAFETY: the length is its own.
        unsafe { VmmAllocation::import_opaque_fd(&gpu, &context, &fd, len) }.expect("the true one");
    }
    let memfd = Host
        .os()
        .memfd_create(c"no export", MemfdFlags::CLOEXEC)
        .expect("a memfd");
    // SAFETY: a probe of the driver's refusal: no allocation is behind it, and nothing is mapped.
    let wrong = unsafe { OpaqueFd::new(memfd).label::<Shareable>() };
    // SAFETY: as above.
    let refused = unsafe { VmmAllocation::import_opaque_fd(&gpu, &context, &wrong, 2 << 20) };
    assert!(refused.is_err());
}
