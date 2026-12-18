//! Vulkan's memory in CUDA, on the A1000: host-visible memory Vulkan allocated and
//! exported as an opaque descriptor imports into CUDA (`cuImportExternalMemory`) and maps as a
//! buffer; CUDA's write is read through Vulkan's own mapping; the buffer cannot be exported
//! again as a dma-buf. A descriptor of the wrong kind (a dma-buf) is refused, and comes
//! back open with no descriptor left behind. A Vulkan timeline semaphore imported into CUDA
//! (`cuImportExternalSemaphore`) is signalled and waited on by a CUDA stream.

#![cfg(feature = "test_hw")]

use core::ptr::null_mut;
use core::time::Duration;
use std::thread::sleep;

use devlib::test_util::absent;
use devlib_cuda::{
    Context, CreateRefusal, ExternalMemory, ExternalSemaphore, ExternalSpec, SemaphoreSpec,
    abi as cu,
};
use devlib_vulkan::{
    BufferUse, Device, DeviceSpec, Exports, Extensions, Instance, InstanceSpec, Memory, MemorySpec,
    PhysicalDevice, Properties, QueueAsk, Select, Semaphore, Timeline, TimelineSpec,
};
use worldports::{Clock, LendFd, OpaqueFd, World};
use worldports_host::Host;

#[devlib::table(library = devlib_vulkan::Vulkan)]
struct Setup {
    vkCreateInstance: _,
}

#[devlib::table(library = devlib_cuda::Cuda, requires("gpu:external" = devlib::Version::number(11070)))]
struct Gpu {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceGetUuid_v2: _,
    cuDeviceGetAttribute: _,
    cuDevicePrimaryCtxRetain: _,
    cuDevicePrimaryCtxRelease_v2: _,
    cuCtxPushCurrent_v2: _,
    cuCtxPopCurrent_v2: _,
    cuImportExternalMemory: _,
    cuExternalMemoryGetMappedBuffer: _,
    cuDestroyExternalMemory: _,
    cuMemFree_v2: _,
    cuMemcpyHtoD_v2: _,
    cuCtxSynchronize: _,
    cuMemGetHandleForAddressRange: _,
    cuImportExternalSemaphore: _,
    cuSignalExternalSemaphoresAsync: _,
    cuWaitExternalSemaphoresAsync: _,
    cuDestroyExternalSemaphore: _,
}

const SIZE: u64 = 2 << 20;
const WORD: u32 = 0xc0de_cafe;

fn open_fds() -> usize {
    std::fs::read_dir("/proc/self/fd").expect("procfs").count()
}

#[test]
fn vulkan_memory_imports_into_cuda_and_cannot_leave_again_as_a_dma_buf() {
    // The tests run on threads of one process: a binding another has begun is waited for.
    let deadline = Host.clock().now() + Duration::from_secs(10);
    let (Ok(setup), Ok(gpu)) = (
        Setup::resolve_by(&Host, deadline),
        Gpu::resolve_by(&Host, deadline),
    ) else {
        return absent("the Vulkan loader and libcuda both");
    };
    let instance = Instance::new(&setup, InstanceSpec::default()).expect("an instance");
    let context = match Context::primary(&gpu, 0) {
        Ok(context) => context,
        Err(e) => return absent(&format!("a CUDA device: {e}")),
    };
    // The Vulkan device CUDA's device 0 is: the same UUID.
    let Ok(physical) = PhysicalDevice::select(
        &instance,
        Select::Uuid(devlib_vulkan::Uuid(context.uuid().0)),
    ) else {
        return absent("CUDA's device among Vulkan's");
    };
    let device = Device::new(
        &physical,
        DeviceSpec {
            queues: &[QueueAsk {
                family: 0,
                count: 1,
            }],
            extensions: Extensions {
                memory_fd: true,
                dma_buf: true,
                ..Extensions::default()
            },
            ..DeviceSpec::default()
        },
    )
    .expect("a device");
    let wanted = BufferUse {
        size: SIZE,
        exports: Exports::OPAQUE_FD,
        ..BufferUse::storage()
    };
    let memory_type = physical
        .facts()
        .memory_types
        .first(
            device
                .buffer_requirements(&wanted)
                .expect("requirements")
                .memory_types,
            Properties::HOST_VISIBLE | Properties::HOST_COHERENT,
        )
        .expect("a host-visible exportable type");
    let asked = MemorySpec {
        size: SIZE,
        memory_type,
        exports: Exports::OPAQUE_FD,
        mapped: true,
    };
    let memory = Memory::new(&device, asked).expect("exportable memory");

    // The import, and a buffer over all of it.
    let fd = memory.export_opaque_fd().expect("exported");
    let spec = ExternalSpec {
        fd,
        size: SIZE,
        dedicated: false,
    };
    // SAFETY: Vulkan's opaque export of `SIZE` bytes on CUDA's own device (the UUIDs match),
    // not dedicated.
    let imported =
        unsafe { ExternalMemory::import_opaque_fd(&gpu, &context, spec) }.expect("imported");
    let buffer = imported.mapped_buffer(&gpu, 0, SIZE).expect("mapped");
    assert_eq!(imported.counts(), 2, "the buffer holds the import");
    assert!(
        imported.mapped_buffer(&gpu, 1, SIZE).is_err(),
        "past the end, refused first"
    );
    {
        let _current = context.current().expect("current");
        let words = vec![WORD; usize::try_from(SIZE / 4).expect("small")];
        // SAFETY: the buffer is device memory of `SIZE` bytes, and `words` holds as many.
        let code =
            unsafe { gpu.cuMemcpyHtoD_v2(buffer.ptr(), words.as_ptr().cast(), words.len() * 4) };
        assert_eq!(code, cu::CUresult::SUCCESS);
        // SAFETY: the context is current.
        assert_eq!(unsafe { gpu.cuCtxSynchronize() }, cu::CUresult::SUCCESS);
    }
    let at = memory.mapped().expect("mapped");
    // SAFETY: CUDA's write is complete (the context synchronised) and nothing writes now.
    let bytes =
        unsafe { core::slice::from_raw_parts(at.as_ptr(), usize::try_from(SIZE).expect("small")) };
    assert!(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .all(|&w| u32::from_ne_bytes(w) == WORD),
        "CUDA's words, read by Vulkan's mapping"
    );

    // The import does not leave CUDA as a dma-buf.
    {
        let _current = context.current().expect("current");
        let mut fd: core::ffi::c_int = -1;
        // SAFETY: `fd` is valid for the write; the range is the buffer, whole.
        let code = unsafe {
            gpu.cuMemGetHandleForAddressRange(
                (&raw mut fd).cast(),
                buffer.ptr(),
                usize::try_from(SIZE).expect("small"),
                cu::CUmemRangeHandleType::DMA_BUF_FD,
                0,
            )
        };
        assert_ne!(
            code,
            cu::CUresult::SUCCESS,
            "no dma-buf export of an import"
        );
        println!("external: CUDA's dma-buf export of the import answers {code:?}");
    }

    // A descriptor of the wrong kind: refused, back open, nothing left behind.
    // A second allocation for the dma-buf: the A1000 reports the two exports compatible only
    // each with itself.
    let other = Memory::new(
        &device,
        MemorySpec {
            exports: Exports::DMA_BUF,
            mapped: false,
            ..asked
        },
    )
    .expect("memory exportable as a dma-buf");
    let buf = other.export_dma_buf().expect("a dma-buf");
    let wrong = OpaqueFd::new(buf.into_descriptor());
    let before = open_fds();
    // SAFETY: deliberately the wrong kind: the driver refuses it, and no import is made.
    let refused = unsafe {
        ExternalMemory::import_opaque_fd(
            &gpu,
            &context,
            ExternalSpec {
                fd: wrong,
                size: SIZE,
                dedicated: false,
            },
        )
    }
    .expect_err("a dma-buf is not an opaque descriptor");
    assert!(
        matches!(refused.error(), CreateRefusal::Refused(_)),
        "{refused}"
    );
    let back = refused.into_spec().fd;
    assert!(back.lend_fd().is_ok(), "the descriptor came back");
    assert_eq!(
        open_fds(),
        before,
        "no descriptor left behind, none closed twice"
    );
    println!("external: a dma-buf given as an opaque descriptor is refused, and comes back open");

    drop(buffer);
    imported.destroy().expect("the last count");
}

#[test]
fn a_vulkan_timeline_is_signalled_and_waited_on_by_a_cuda_stream() {
    // The tests run on threads of one process: a binding another has begun is waited for.
    let deadline = Host.clock().now() + Duration::from_secs(10);
    let (Ok(setup), Ok(gpu)) = (
        Setup::resolve_by(&Host, deadline),
        Gpu::resolve_by(&Host, deadline),
    ) else {
        return absent("the Vulkan loader and libcuda both");
    };
    let instance = Instance::new(&setup, InstanceSpec::default()).expect("an instance");
    let context = match Context::primary(&gpu, 0) {
        Ok(context) => context,
        Err(e) => return absent(&format!("a CUDA device: {e}")),
    };
    let Ok(physical) = PhysicalDevice::select(
        &instance,
        Select::Uuid(devlib_vulkan::Uuid(context.uuid().0)),
    ) else {
        return absent("CUDA's device among Vulkan's");
    };
    let device = Device::new(
        &physical,
        DeviceSpec {
            queues: &[QueueAsk {
                family: 0,
                count: 1,
            }],
            extensions: Extensions {
                semaphore_fd: true,
                ..Extensions::default()
            },
            ..DeviceSpec::default()
        },
    )
    .expect("a device");
    let timeline = Semaphore::<_, Timeline>::new(
        &device,
        TimelineSpec {
            initial: 0,
            exportable: true,
        },
    )
    .expect("an exportable timeline");
    let fd = timeline
        .export_opaque_fd()
        .expect("exported")
        .forget_label();
    let spec = SemaphoreSpec { fd, timeline: true };
    // SAFETY: a timeline's opaque export on CUDA's own device (the UUIDs match).
    let imported =
        unsafe { ExternalSemaphore::import_opaque_fd(&gpu, &context, spec) }.expect("imported");
    assert!(imported.is_timeline());
    let stream: cu::CUstream = null_mut();
    let current = context.current().expect("current");

    // CUDA signals, Vulkan reads.
    // SAFETY: the null stream of the current context; 5 is above every value signalled.
    unsafe { imported.signal(&gpu, stream, 5) }.expect("signal queued");
    // SAFETY: the context is current.
    assert_eq!(unsafe { gpu.cuCtxSynchronize() }, cu::CUresult::SUCCESS);
    assert_eq!(timeline.value(), Ok(5), "CUDA's signal, read by Vulkan");

    // CUDA waits for 9 and then signals 10; the host's signal of 9 releases it.
    // SAFETY: as above.
    unsafe { imported.wait(&gpu, stream, 9) }.expect("wait queued");
    // SAFETY: as above; 10 is above every value signalled.
    unsafe { imported.signal(&gpu, stream, 10) }.expect("signal queued");
    sleep(Duration::from_millis(50));
    assert_eq!(timeline.value(), Ok(5), "the stream holds at its wait");
    // SAFETY: 9 is above the counter (5), and no signal of it is pending but CUDA's 10, which
    // waits for this one.
    unsafe { timeline.signal(9) }.expect("the host's signal");
    let by = Host.clock().now() + Duration::from_secs(5);
    assert_eq!(
        timeline.wait_by(10, by),
        Ok(Some(())),
        "CUDA's signal after its wait"
    );
    // SAFETY: the context is current.
    assert_eq!(unsafe { gpu.cuCtxSynchronize() }, cu::CUresult::SUCCESS);

    println!(
        "external: a Vulkan timeline imported into CUDA: signal 5 read back, a wait for 9 held \
         the stream until the host signalled, then 10"
    );
    drop(current);
    imported.destroy().expect("the last count");
}
