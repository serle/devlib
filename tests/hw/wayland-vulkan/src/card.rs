//! The compositor's GPU, through CUDA to draw and through Vulkan to copy.

use core::ffi::{CStr, c_char, c_void};
use core::ptr::{null, null_mut};
use core::time::Duration;
use std::path::Path;
use std::rc::Rc;

use devlib_cuda::{Context, ExternalSemaphore, SemaphoreSpec, abi as cu};
use devlib_vulkan::{
    Bound, Device, DeviceSpec, Extensions, Instance, InstanceSpec, PhysicalDevice, Queue, QueueAsk,
    Select, Semaphore, Timeline, TimelineSpec, Uuid, abi,
};
use worldports::{Clock, World};
use worldports_host::Host;

use crate::text::FONT;

#[devlib::table(library = devlib_vulkan::Vulkan)]
struct Setup {
    vkCreateInstance: _,
}

/// What a picture records and submits with.
#[devlib::table(library = devlib_vulkan::Vulkan, per_handle(handle = abi::VkDevice))]
pub(crate) struct Record {
    pub(crate) vkCreateBuffer: _,
    pub(crate) vkDestroyBuffer: _,
    pub(crate) vkBindBufferMemory2: _,
    vkCreateCommandPool: _,
    vkDestroyCommandPool: _,
    pub(crate) vkAllocateCommandBuffers: _,
    pub(crate) vkBeginCommandBuffer: _,
    pub(crate) vkEndCommandBuffer: _,
    pub(crate) vkCmdPipelineBarrier2: _,
    pub(crate) vkCmdCopyBufferToImage: _,
    pub(crate) vkCmdCopyImageToBuffer: _,
    pub(crate) vkQueueSubmit2: _,
    vkQueueWaitIdle: _,
}

#[devlib::table(library = devlib_cuda::Cuda, requires("picture:external" = devlib::Version::number(11070)))]
pub(crate) struct Draw {
    cuInit: _,
    cuDeviceGet: _,
    cuDeviceGetUuid_v2: _,
    cuDeviceGetPCIBusId: _,
    cuDevicePrimaryCtxRetain: _,
    cuDevicePrimaryCtxRelease_v2: _,
    cuCtxPushCurrent_v2: _,
    cuCtxPopCurrent_v2: _,
    cuModuleLoadData: _,
    cuModuleGetFunction: _,
    cuModuleUnload: _,
    cuStreamCreate: _,
    cuStreamSynchronize: _,
    cuStreamDestroy_v2: _,
    pub(crate) cuMemAlloc_v2: _,
    pub(crate) cuMemFree_v2: _,
    pub(crate) cuMemHostAlloc: _,
    pub(crate) cuMemFreeHost: _,
    cuMemcpyHtoD_v2: _,
    pub(crate) cuMemcpyHtoDAsync_v2: _,
    pub(crate) cuLaunchKernel: _,
    pub(crate) cuImportExternalMemory: _,
    pub(crate) cuExternalMemoryGetMappedBuffer: _,
    pub(crate) cuDestroyExternalMemory: _,
    cuImportExternalSemaphore: _,
    cuDestroyExternalSemaphore: _,
    cuSignalExternalSemaphoresAsync: _,
}

/// How many arguments `draw` takes.
pub(crate) const ARGUMENTS: usize = 10;

const DRAW: &CStr =
    match CStr::from_bytes_with_nul(concat!(include_str!("draw.ptx"), "\0").as_bytes()) {
        Ok(text) => text,
        Err(_) => panic!("draw.ptx holds a zero byte"),
    };

/// The answer of a call that this package has no way round.
#[track_caller]
pub(crate) fn ok(code: cu::CUresult) {
    assert_eq!(code, cu::CUresult::SUCCESS);
}

/// As [`ok`], of Vulkan's calls.
#[track_caller]
pub(crate) fn done(code: abi::VkResult) {
    assert!(!code.failed(), "{code}");
}

/// One GPU: a CUDA stream that draws, a Vulkan queue that copies, and the timeline that puts
/// the copy after the drawing.
pub struct Card {
    pub(crate) draw: devlib_cuda::Bound<Host, &'static Draw>,
    pub(crate) stream: cu::CUstream,
    pub(crate) kernel: cu::CUfunction,
    pub(crate) font: cu::CUdeviceptr,
    module: cu::CUmodule,
    /// The timeline `drawn`, as CUDA signals it.
    pub(crate) signals: ExternalSemaphore<Host>,
    pub(crate) context: Context<Host>,

    pub(crate) drawn: Semaphore<Host, Timeline>,
    /// Raised to a drawing's turn once its copy is done: a copy is recorded once, and Vulkan
    /// forbids submitting it again while it runs.
    pub(crate) copied: Semaphore<Host, Timeline>,
    pub(crate) pool: abi::VkCommandPool,
    pub(crate) record: Bound<Host, Record>,
    pub(crate) queue: Queue<Host>,
    /// The GPU, as Vulkan has it.
    pub device: Device<Host>,
}

impl Card {
    /// The GPU behind a render node such as `/dev/dri/renderD128`; `None` where CUDA or Vulkan
    /// does not have it.
    pub fn on(node: &Path) -> Option<Rc<Self>> {
        // `/sys/class/drm/renderD128/device` leads to a directory named by the PCI address.
        let link = Path::new("/sys/class/drm")
            .join(node.file_name()?)
            .join("device");
        let address = std::fs::canonicalize(link).ok()?;
        let address = address.file_name()?.to_str()?.to_ascii_lowercase();

        // Another thread of the process may have begun a binding: it is waited for.
        let deadline = Host.clock().now() + Duration::from_secs(10);
        let draw = Draw::resolve_by(&Host, deadline).ok()?;
        let context = (0..)
            .map_while(|ordinal| Context::primary(&draw, ordinal).ok())
            .find(|context| {
                let mut name = [0 as c_char; 32];
                // SAFETY: `name` is valid for the 32 bytes the call may write.
                ok(unsafe { draw.cuDeviceGetPCIBusId(name.as_mut_ptr(), 32, context.device()) });
                // SAFETY: the call stored a string that ends inside `name`.
                let name = unsafe { CStr::from_ptr(name.as_ptr()) };
                name.to_bytes().eq_ignore_ascii_case(address.as_bytes())
            })?;

        let setup = Setup::resolve_by(&Host, deadline).ok()?;
        let instance = Instance::new(&setup, InstanceSpec::default()).ok()?;
        let physical =
            PhysicalDevice::select(&instance, Select::Uuid(Uuid(context.uuid().0))).ok()?;
        let spec = DeviceSpec {
            queues: &[QueueAsk {
                family: 0,
                count: 1,
            }],
            extensions: Extensions {
                memory_fd: true,
                dma_buf: true,
                drm_format_modifier: true,
                semaphore_fd: true,
                queue_family_foreign: true,
                ..Extensions::default()
            },
            ..DeviceSpec::default()
        };
        let device = Device::new(&physical, spec).expect("a device that shares");
        Some(Rc::new(Self::with(draw, context, device)))
    }

    fn with(
        draw: devlib_cuda::Bound<Host, &'static Draw>,
        context: Context<Host>,
        device: Device<Host>,
    ) -> Self {
        let spec = TimelineSpec {
            initial: 0,
            exportable: true,
        };
        let drawn = Semaphore::<_, Timeline>::new(&device, spec).expect("a timeline");
        let copied =
            Semaphore::<_, Timeline>::new(&device, TimelineSpec::default()).expect("another");
        let fd = drawn.export_opaque_fd().expect("exported").forget_label();
        // SAFETY: the opaque export of a timeline on CUDA's own device: the UUIDs match.
        let signals = unsafe {
            ExternalSemaphore::import_opaque_fd(
                &draw,
                &context,
                SemaphoreSpec { fd, timeline: true },
            )
        }
        .expect("CUDA takes the timeline");

        let queue = device.queue(0, 0).expect("queue 0 of family 0");
        let record = device.table::<Record>().expect("the recording calls");
        let mut pool = null_mut();
        let info = abi::VkCommandPoolCreateInfo {
            // A picture's copy is recorded again when the size it copies changes.
            flags: abi::VkCommandPoolCreateFlags::RESET_COMMAND_BUFFER_BIT,
            ..abi::VkCommandPoolCreateInfo::new()
        };
        // SAFETY: the device is live; the structure (family 0) and `pool` are live for the call.
        done(unsafe {
            record.vkCreateCommandPool(device.as_ptr(), &raw const info, null(), &raw mut pool)
        });

        let (mut module, mut kernel, mut stream, mut font) =
            (null_mut(), null_mut(), null_mut(), 0);
        {
            let _current = context.current().expect("current");
            let bytes = size_of_val(&FONT);
            // A kernel built from another source would read arguments it is not given.
            let text = DRAW.to_str().expect("PTX is ASCII");
            let takes = |n: usize| text.contains(&format!("draw_param_{n}"));
            assert!(
                takes(ARGUMENTS - 1) && !takes(ARGUMENTS),
                "draw.ptx was not built from this draw.cu"
            );
            // SAFETY: the context is current; `DRAW` is a text that ends in zero and holds a
            // kernel `draw`; each result is live for its store.
            unsafe {
                ok(draw.cuModuleLoadData(&raw mut module, DRAW.as_ptr().cast()));
                ok(draw.cuModuleGetFunction(&raw mut kernel, module, c"draw".as_ptr()));
                ok(draw.cuStreamCreate(&raw mut stream, 0));
                ok(draw.cuMemAlloc_v2(&raw mut font, bytes));
                ok(draw.cuMemcpyHtoD_v2(font, FONT.as_ptr().cast::<c_void>(), bytes));
            }
        }
        Self {
            draw,
            stream,
            kernel,
            font,
            module,
            signals,
            context,
            drawn,
            copied,
            pool,
            record,
            queue,
            device,
        }
    }

    /// Waits for all that was drawn and copied.
    pub fn idle(&self) {
        {
            let _current = self.context.current().expect("current");
            // SAFETY: the stream is this value's.
            ok(unsafe { self.draw.cuStreamSynchronize(self.stream) });
        }
        // SAFETY: the queue is this value's, used from its one thread.
        done(unsafe { self.record.vkQueueWaitIdle(self.queue.as_ptr()) });
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        self.idle();
        // SAFETY: no work is pending, and every picture is gone: each holds this value.
        unsafe {
            self.record
                .vkDestroyCommandPool(self.device.as_ptr(), self.pool, null())
        };
        let _current = self.context.current().expect("current");
        // SAFETY: as above; each was made once, by `with`.
        unsafe {
            ok(self.draw.cuMemFree_v2(self.font));
            ok(self.draw.cuStreamDestroy_v2(self.stream));
            ok(self.draw.cuModuleUnload(self.module));
        }
    }
}
