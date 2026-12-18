//! Memory CUDA allocated and goes on writing, seen by another process through Vulkan: the
//! descriptor of a CUDA allocation imports into Vulkan as an opaque one, on the device of the
//! same UUID, and a Vulkan copy reads it. A copy that starts after a run of CUDA's is known to
//! have ended sees all that the run wrote.

#![cfg(feature = "test_hw")]

#[path = "../../../../crates/devlib-vulkan/tests/common/mod.rs"]
mod common;
#[path = "../../../../crates/devlib-vulkan/tests/common/gpu.rs"]
mod gpu;

use core::ffi::c_void;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU32, Ordering, fence};
use core::time::Duration;
use std::os::fd::{AsRawFd, OwnedFd};
use std::time::Instant;

use devlib::test_util::{Pictures, absent, watched_by, watching};
use devlib_cuda::{Context, Location, VmmAllocation, VmmSpec, abi as cu};
use devlib_vulkan::{
    BufferUse, Exports, Memory, MemorySpec, OpaqueImport, PhysicalDevice, Properties, Select, abi,
};
use gpu::Gpu;
use worldports::{
    Clock, FdOf, Fs, IntoOwnedFd, MapFlags, Mapping, MemfdFlags, OpaqueFd, Os, Prot, Timestamp,
    World,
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
    cuMemcpyHtoD_v2: _,
    cuMemcpyHtoDAsync_v2: _,
    cuMemHostAlloc: _,
    cuMemFreeHost: _,
    cuModuleLoadData: _,
    cuModuleUnload: _,
    cuModuleGetFunction: _,
    cuStreamCreate: _,
    cuStreamQuery: _,
    cuStreamDestroy_v2: _,
    cuLaunchKernel: _,
}

/// Long enough for another test of this process to have resolved the same table.
fn soon() -> Timestamp {
    Host.clock().now() + Duration::from_secs(10)
}

/// Writes `value` into every word, as the NVIDIA assembler has it: built with no tool.
const FILL: &core::ffi::CStr = c"
.version 7.0
.target sm_52
.address_size 64
.visible .entry fill(.param .u64 at, .param .u32 value) {
    .reg .u64 %a, %o;
    .reg .u32 %v, %b, %n, %t, %i;
    ld.param.u64 %a, [at];
    ld.param.u32 %v, [value];
    cvta.to.global.u64 %a, %a;
    mov.u32 %b, %ctaid.x;
    mov.u32 %n, %ntid.x;
    mov.u32 %t, %tid.x;
    mad.lo.u32 %i, %b, %n, %t;
    mul.wide.u32 %o, %i, 4;
    add.u64 %a, %a, %o;
    st.global.u32 [%a], %v;
    ret;
}
";

/// The marks of a run, on a page two processes share: `[begun, ended]`.
fn marks(file: &FdOf<Host>, prot: Prot) -> impl Mapping + use<> {
    let map = Host.os().mmap_file(file, 0, 4096, prot, MapFlags::SHARED);
    map.expect("the marks' page")
}

fn words(page: &impl Mapping) -> &[AtomicU32; 2] {
    #[expect(clippy::cast_ptr_alignment, reason = "a mapping begins at a page")]
    let at = page.as_ptr().cast::<[AtomicU32; 2]>();
    // SAFETY: the page is mapped for the borrow and aligned, holds both words, and both
    // processes reach them by atomics alone.
    unsafe { &*at }
}

#[test]
fn a_copy_after_a_run_ended_sees_all_of_it() {
    let Ok(gpu) = Share::resolve_by(&Host, soon()) else {
        return absent("libcuda");
    };
    let Ok(context) = Context::primary(&gpu, 0) else {
        return absent("a CUDA device");
    };
    let spec = VmmSpec {
        size: 2 << 20,
        location: Location::Device,
        exportable: true,
        rdma: false,
    };
    let memory = VmmAllocation::new(&gpu, &context, spec).expect("an allocation");
    let fd = memory.export_opaque_fd(&gpu).expect("exported");
    let fd = fd
        .forget_label()
        .into_owned_fd()
        .expect("a real descriptor");
    let file = Host.os().memfd_create(c"marks", MemfdFlags::CLOEXEC);
    let file = file.expect("a memfd");
    Host.fs().set_len(&file, 4096).expect("its length");
    let page = marks(&file, Prot::READ_WRITE);
    let [begun, ended] = words(&page);
    let file = file.into_owned_fd().expect("a real descriptor");
    let uuid: Vec<String> = context.uuid().0.iter().map(u8::to_string).collect();
    let path = format!("/proc/{}/fd/{}", std::process::id(), file.as_raw_fd());
    let facts = format!("{} {} {path}", uuid.join(","), memory.len());

    let _current = context.current().expect("current");
    let ok = |code| assert_eq!(code, cu::CUresult::SUCCESS);
    let (mut module, mut kernel, mut stream) = (null_mut(), null_mut(), null_mut());
    let mut host = null_mut();
    // SAFETY: the context is current, the text ends in zero, and the result is live for its store.
    ok(unsafe { gpu.cuModuleLoadData(&raw mut module, FILL.as_ptr().cast()) });
    // SAFETY: as above, and the module holds the kernel.
    ok(unsafe { gpu.cuModuleGetFunction(&raw mut kernel, module, c"fill".as_ptr()) });
    // SAFETY: as above.
    ok(unsafe { gpu.cuStreamCreate(&raw mut stream, 0) });
    // SAFETY: as above.
    ok(unsafe { gpu.cuMemHostAlloc(&raw mut host, memory.len(), 0) });
    watched_by("the_watcher_of_runs", fd, &facts, |run| {
        begun.store(run, Ordering::Relaxed);
        fence(Ordering::Release);
        // Some runs are slow to start, so that a copy may well come before their writing.
        let until = Instant::now() + Duration::from_micros(u64::from(run % 8) * 50);
        while Instant::now() < until {
            core::hint::spin_loop();
        }
        if run % 2 == 0 {
            let (mut at, mut value) = (memory.ptr(), run);
            let mut arguments: [*mut c_void; 2] = [(&raw mut at).cast(), (&raw mut value).cast()];
            let blocks = u32::try_from(memory.len() / 4 / 256).expect("small");
            // SAFETY: the kernel takes those two arguments, copied before the call returns, and
            // writes 256 words for each block: the allocation's length.
            ok(unsafe {
                gpu.cuLaunchKernel(
                    kernel,
                    blocks,
                    1,
                    1,
                    256,
                    1,
                    1,
                    0,
                    stream,
                    arguments.as_mut_ptr(),
                    null_mut(),
                )
            });
        } else {
            // SAFETY: the host memory is as long, aligned to a page, and the stream is idle.
            unsafe { core::slice::from_raw_parts_mut(host.cast::<u32>(), memory.len() / 4) }
                .fill(run);
            // SAFETY: both hold the length, and live until the stream is idle.
            ok(unsafe { gpu.cuMemcpyHtoDAsync_v2(memory.ptr(), host, memory.len(), stream) });
        }
        loop {
            // SAFETY: the stream is this test's.
            match unsafe { gpu.cuStreamQuery(stream) } {
                cu::CUresult::NOT_READY => core::hint::spin_loop(),
                code => break ok(code),
            }
        }
        ended.store(run, Ordering::Release);
    });
    // SAFETY: it was allocated once above, and the stream is idle.
    ok(unsafe { gpu.cuMemFreeHost(host) });
    // SAFETY: as above.
    ok(unsafe { gpu.cuStreamDestroy_v2(stream) });
    // SAFETY: as above.
    ok(unsafe { gpu.cuModuleUnload(module) });
}

#[test]
fn the_watcher_of_runs() {
    let Some((fd, told)) = watching() else {
        return;
    };
    let mut facts = told.split(' ');
    let mut fact = || facts.next().expect("three facts");
    let (uuid, size) = (fact(), fact().parse().expect("a length"));
    let file = std::fs::File::open(fact()).expect("the marks");
    let file = Host.os().adopt_fd(file.into()).expect("adopted");
    let page = marks(&file, Prot::READ);
    let [begun, ended] = words(&page);
    let mut watched = Watched::new(fd, uuid, size);

    const ROUNDS: usize = 2_000;
    let (mut runs, mut last) = (0, 0);
    for _ in 0..ROUNDS {
        // Each copy is of a run the last one did not see.
        let run = next(ended, last);
        let words = watched.take();
        let old = words.iter().filter(|word| **word < run).count();
        assert_eq!(old, 0, "cells older than run {run}, which had ended");
        runs += usize::from(run > last);
        last = run;
    }
    // The control: copies that start while their run goes on. Old cells show that the test
    // above can see them.
    let (mut with_old, mut going_on) = (0, 0);
    for _ in 0..ROUNDS {
        let run = next(begun, last);
        going_on += usize::from(ended.load(Ordering::Acquire) < run);
        let words = watched.take();
        with_old += usize::from(words.iter().any(|word| *word < run));
        last = run;
    }
    println!(
        "watched: {ROUNDS} copies after `ended`, of {runs} runs: none with an old cell; {ROUNDS} copies after \
         `begun`, {going_on} of them before `ended`: {with_old} with old cells"
    );
    assert!(with_old > 0, "the control saw nothing");
}

/// The mark once it is past `last`. The limit is on this one wait, so a slow machine does not
/// look like a writer that stopped.
fn next(mark: &AtomicU32, last: u32) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let run = mark.load(Ordering::Acquire);
        if run > last {
            return run;
        }
        assert!(Instant::now() < deadline, "the writer stood still");
        core::hint::spin_loop();
    }
}

#[test]
fn vulkan_in_another_process_sees_cuda_write() {
    let Ok(gpu) = Share::resolve_by(&Host, soon()) else {
        return absent("libcuda");
    };
    let Ok(context) = Context::primary(&gpu, 0) else {
        return absent("a CUDA device");
    };
    let spec = VmmSpec {
        size: 2 << 20,
        location: Location::Device,
        exportable: true,
        rdma: false,
    };
    let memory = VmmAllocation::new(&gpu, &context, spec).expect("an allocation");
    let fd = memory.export_opaque_fd(&gpu).expect("exported");
    let fd: OwnedFd = fd
        .forget_label()
        .into_owned_fd()
        .expect("a real descriptor");
    let uuid: Vec<String> = context.uuid().0.iter().map(u8::to_string).collect();
    let facts = format!("{} {}", uuid.join(","), memory.len());
    let _current = context.current().expect("current");
    let mut words = vec![0_u32; memory.len() / 4];
    watched_by("the_watcher", fd, &facts, |picture| {
        words.fill(picture);
        let from = words.as_ptr().cast();
        // SAFETY: the allocation is mapped, and both hold its length.
        let code = unsafe { gpu.cuMemcpyHtoD_v2(memory.ptr(), from, memory.len()) };
        assert_eq!(code, cu::CUresult::SUCCESS);
    });
}

/// CUDA's memory as the watching process has it: a copy of it can be taken.
struct Watched {
    gpu: Gpu,
    from: abi::VkBuffer,
    into: abi::VkBuffer,
    size: u64,
    _shared: Memory<Host>,
    out: Memory<Host>,
}

impl Watched {
    /// Imports `fd`, CUDA's export of `size` bytes on the GPU of that UUID.
    fn new(fd: OwnedFd, uuid: &str, size: u64) -> Self {
        let uuid: Vec<u8> = uuid
            .split(',')
            .map(|b| b.parse().expect("a byte"))
            .collect();
        let uuid = devlib_vulkan::Uuid(uuid.try_into().expect("sixteen"));
        let instance = common::instance().expect("Vulkan");
        let physical =
            PhysicalDevice::select(&instance, Select::Uuid(uuid)).expect("the writer's GPU");
        let device = common::device_on(&physical);
        let types = &physical.facts().memory_types;
        let wanted = |exports| BufferUse {
            size,
            exports,
            ..BufferUse::storage()
        };
        let needs = |exports| {
            device
                .buffer_requirements(&wanted(exports))
                .expect("requirements")
        };

        let offered = needs(Exports::OPAQUE_FD).memory_types;
        let spec = OpaqueImport {
            fd: OpaqueFd::new(Host.os().adopt_fd(fd).expect("adopted")),
            size,
            memory_type: types
                .first(offered, Properties::DEVICE_LOCAL)
                .expect("a type"),
        };
        // SAFETY: CUDA's export of that many bytes of device memory, on this GPU, not dedicated.
        let shared = unsafe { Memory::import_opaque_fd(&device, spec) }.expect("imported");
        let seen = Properties::HOST_VISIBLE | Properties::HOST_COHERENT | Properties::HOST_CACHED;
        let spec = MemorySpec {
            size,
            memory_type: types
                .first(needs(Exports::empty()).memory_types, seen)
                .expect("a type"),
            exports: Exports::empty(),
            mapped: true,
        };
        let out = Memory::new(&device, spec).expect("host memory");
        let gpu = Gpu::new(device);
        let (none, opaque) = (
            abi::VkExternalMemoryHandleTypeFlags::empty(),
            abi::VkExternalMemoryHandleTypeFlags::OPAQUE_FD_BIT,
        );
        let from = gpu.buffer(&shared, size, opaque, abi::VkSharingMode::EXCLUSIVE);
        let into = gpu.buffer(&out, size, none, abi::VkSharingMode::EXCLUSIVE);
        Self {
            gpu,
            from,
            into,
            size,
            _shared: shared,
            out,
        }
    }

    /// Copies all of it, with a copy that starts during this call, and answers what it found.
    fn take(&mut self) -> &[u32] {
        let cmd = self.gpu.begin();
        self.gpu.copy(cmd, self.from, self.into, self.size);
        self.gpu.to_host(cmd, self.into);
        self.gpu.submit(cmd, &[], &[]);
        self.gpu.idle();
        let at = self.out.mapped().expect("mapped").cast::<u32>();
        let words = usize::try_from(self.size / 4).expect("small");
        // SAFETY: the mapping holds `words` words; the queue is idle, and the next copy needs this
        // borrow to have ended.
        unsafe { core::slice::from_raw_parts(at.as_ptr(), words) }
    }
}

#[test]
fn the_watcher() {
    let Some((fd, told)) = watching() else {
        return;
    };
    let (uuid, size) = told.split_once(' ').expect("two facts");
    let mut watched = Watched::new(fd, uuid, size.parse().expect("a length"));
    let mut pictures = Pictures::default();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !pictures.enough() {
        assert!(Instant::now() < deadline, "the writer stood still");
        pictures.look(watched.take());
    }
    println!(
        "watched: CUDA's {size} bytes through Vulkan: {} fresh pictures, {} torn",
        pictures.fresh, pictures.torn
    );
}
