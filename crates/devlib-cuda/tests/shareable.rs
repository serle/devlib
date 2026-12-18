//! A VMM allocation shared by POSIX descriptor, on the A1000: exported, imported in this process
//! and in a second process the descriptor is passed to, mapped, read back byte for byte, and
//! exported again from the import as a dma-buf (never as a POSIX descriptor: the driver
//! answers `INVALID_VALUE`, so the owner refuses it first). An allocation not made exportable is refused
//! before any call. Where the library or a device is absent, the test says so and passes.
//!
//! The second process is this test binary again, running `the_other_process_imports` with the
//! descriptor's number in `DEVLIB_SHARE_FD` (inherited: the parent clears close-on-exec on a
//! duplicate). Run alone, that test does nothing.

use core::ffi::c_void;
use std::os::fd::{FromRawFd, OwnedFd};
use std::process::Command;

use devlib::LoadError;
use devlib::test_util::{Watch, absent};
use devlib_cuda::{Context, Location, Shareable, VmmAllocation, VmmSpec, abi};
use worldports::{LendFd, OpaqueFd, Os, World};
use worldports_host::{Host, observed};

#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:vmm" = devlib::Version::number(11070)))]
struct Share {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceGetUuid_v2: _,
    cuDeviceGetAttribute: _,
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
    cuMemGetHandleForAddressRange: _,
    cuMemcpyHtoD_v2: _,
    cuMemcpyDtoH_v2: _,
}

type Gpu<W> = devlib_cuda::Bound<W, &'static Share>;

const SIZE: usize = 2 << 20;

fn setup<W: World>(w: &W) -> Option<(Gpu<W>, Context<W>)> {
    let gpu = match Share::resolve(w) {
        Ok(gpu) => gpu,
        Err(LoadError::NotOffered { symbol: None, .. }) => {
            absent("libcuda.so.1 is not installed");
            return None;
        }
        Err(other) => panic!("libcuda is installed and did not resolve: {other}"),
    };
    match Context::primary(&gpu, 0) {
        Ok(context) => Some((gpu, context)),
        Err(e) if e.code() == abi::CUresult::NO_DEVICE => {
            absent("the driver lists no device");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn pattern() -> Vec<u8> {
    (0..SIZE)
        .map(|i| u8::try_from(i * 7 % 251).expect("below 251"))
        .collect()
}

/// Reads `memory` whole.
fn read<W: World>(gpu: &Gpu<W>, context: &Context<W>, memory: &VmmAllocation<W>) -> Vec<u8> {
    let _current = context.current().expect("current");
    let mut back = vec![0_u8; memory.len()];
    // SAFETY: the allocation is mapped and readable by the device, and `back` holds its size.
    let code = unsafe {
        gpu.cuMemcpyDtoH_v2(
            back.as_mut_ptr().cast::<c_void>(),
            memory.ptr(),
            memory.len(),
        )
    };
    assert_eq!(code, abi::CUresult::SUCCESS);
    back
}

/// How many descriptors this process has open.
fn open_descriptors() -> usize {
    std::fs::read_dir("/proc/self/fd").expect("procfs").count()
}

#[test]
fn an_exported_allocation_imports_here_and_in_another_process() {
    let watch = Watch::family("cuda");
    let w = observed! { observer: watch.clone() };
    let Some((gpu, context)) = setup(&w) else {
        return;
    };

    let plain = VmmSpec {
        size: SIZE,
        location: Location::Device,
        exportable: false,
        rdma: false,
    };
    let plain = VmmAllocation::new(&gpu, &context, plain).expect("an allocation");
    let calls = watch.of("cuda.cuMemExportToShareableHandle").entered;
    let refused = plain.export_opaque_fd(&gpu).expect_err("not exportable");
    assert!(refused.to_string().contains("NOT_SUPPORTED"), "{refused}");
    assert_eq!(
        watch.of("cuda.cuMemExportToShareableHandle").entered,
        calls,
        "no call"
    );

    let spec = VmmSpec {
        size: SIZE,
        location: Location::Device,
        exportable: true,
        rdma: true,
    };
    let memory = VmmAllocation::new(&gpu, &context, spec).expect("an exportable allocation");
    let bytes = pattern();
    {
        let _current = context.current().expect("current");
        // SAFETY: the allocation is mapped and holds `SIZE` bytes.
        let code = unsafe { gpu.cuMemcpyHtoD_v2(memory.ptr(), bytes.as_ptr().cast(), SIZE) };
        assert_eq!(code, abi::CUresult::SUCCESS);
    }
    let fd = memory.export_opaque_fd(&gpu).expect("exported");

    // In this process: a second mapping of the same memory.
    // SAFETY: the descriptor is `memory`'s own export, of `SIZE` bytes.
    let here = unsafe { VmmAllocation::import_opaque_fd(&gpu, &context, &fd, memory.len()) }
        .expect("imported");
    assert_ne!(here.ptr(), memory.ptr());
    assert_eq!(
        read(&gpu, &context, &here),
        bytes,
        "one memory, two mappings"
    );
    here.export_dma_buf(&gpu)
        .expect("the import exports a dma-buf");
    let again = here
        .export_opaque_fd(&gpu)
        .expect_err("an import is passed on as it came");
    assert!(again.to_string().contains("NOT_SUPPORTED"), "{again}");

    // `cuMemImportFromShareableHandle` takes no ownership of the descriptor (unlike
    // `cuImportExternalMemory`, which takes it on success): the import borrows it, so it is
    // still open after the import and its release, and the count of descriptors comes back.
    drop(here);
    let number = std::os::fd::AsRawFd::as_raw_fd(&fd.lend_fd().expect("a real descriptor"));
    let baseline = open_descriptors();
    for _ in 0..3 {
        // SAFETY: as above.
        let more = unsafe { VmmAllocation::import_opaque_fd(&gpu, &context, &fd, memory.len()) }
            .expect("imported again");
        drop(more);
    }
    assert_eq!(
        open_descriptors(),
        baseline,
        "no descriptor taken, none left behind"
    );
    // SAFETY: a query of a number this test holds open.
    let flags = unsafe { libc::fcntl(number, libc::F_GETFD) };
    assert!(flags >= 0, "the caller's descriptor is open");

    // A failed import borrows too: a descriptor that is no allocation's export answers
    // UNKNOWN (999), and stays open. The catalogue's rows say the same.
    let memfd = w
        .os()
        .memfd_create(c"not-an-export", worldports::MemfdFlags::CLOEXEC)
        .expect("a memfd");
    // SAFETY: a probe of the driver's own refusal: it reads the descriptor's file, finds no
    // allocation behind it, and maps nothing.
    let wrong = unsafe { OpaqueFd::new(memfd).label::<Shareable>() };
    let before = open_descriptors();
    // SAFETY: as above.
    let refused = unsafe { VmmAllocation::import_opaque_fd(&gpu, &context, &wrong, 1 << 21) }
        .map(drop)
        .expect_err("a memfd is no export");
    assert!(refused.to_string().contains("UNKNOWN"), "{refused}");
    assert_eq!(
        open_descriptors(),
        before,
        "the failed import kept nothing and closed nothing"
    );
    let row = |name: &str| {
        devlib_cuda::Cuda::PROTOTYPES
            .iter()
            .find(|p| p.name == name)
            .and_then(|p| p.takes)
            .map(|t| t.when)
    };
    assert_eq!(
        row("cuMemImportFromShareableHandle"),
        Some(devlib::abi::Taken::Never)
    );
    assert_eq!(
        row("cuImportExternalMemory"),
        Some(devlib::abi::Taken::Varies)
    );

    // In another process: the descriptor inherited by number.
    let lent = fd.lend_fd().expect("a real descriptor");
    // SAFETY: a duplicate without close-on-exec, for the child to inherit; closed below.
    let inherited = unsafe { libc::dup(std::os::fd::AsRawFd::as_raw_fd(&lent)) };
    assert!(inherited >= 0);
    let status = Command::new(std::env::current_exe().expect("this binary"))
        .args(["--exact", "the_other_process_imports", "--nocapture"])
        .env("DEVLIB_SHARE_FD", inherited.to_string())
        .env("DEVLIB_SHARE_LEN", memory.len().to_string())
        .status()
        .expect("the child runs");
    // SAFETY: the duplicate is this test's.
    unsafe { libc::close(inherited) };
    assert!(
        status.success(),
        "the other process imported and read every byte"
    );
    println!(
        "shareable: {} bytes imported here and in another process; re-exported as a dma-buf",
        memory.len()
    );
}

#[test]
fn the_other_process_imports() {
    let (Ok(number), Ok(len)) = (
        std::env::var("DEVLIB_SHARE_FD"),
        std::env::var("DEVLIB_SHARE_LEN"),
    ) else {
        // Run by the parent test only; alone it has nothing to import.
        return;
    };
    let Some((gpu, context)) = setup(&Host) else {
        return;
    };
    let number: i32 = number.parse().expect("a number");
    let len: usize = len.parse().expect("a length");
    // SAFETY: the parent passed this number open, for this process alone.
    let owned = unsafe { OwnedFd::from_raw_fd(number) };
    let fd = Host.os().adopt_fd(owned).expect("adopted");
    // SAFETY: the parent's export of a VMM allocation, as its label says.
    let fd = unsafe { OpaqueFd::new(fd).label::<Shareable>() };
    // SAFETY: the parent says the allocation is `len` bytes.
    let memory =
        unsafe { VmmAllocation::import_opaque_fd(&gpu, &context, &fd, len) }.expect("imported");
    assert_eq!(
        read(&gpu, &context, &memory),
        pattern(),
        "the parent's bytes"
    );
    memory
        .export_dma_buf(&gpu)
        .expect("re-exported as a dma-buf");
}
