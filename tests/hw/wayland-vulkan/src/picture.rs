//! One picture: the buffer CUDA draws in, and the image the compositor reads.

use core::ffi::c_void;
use core::ptr::{null, null_mut};
use core::time::Duration;
use std::rc::Rc;

use devlib_cuda::{ExternalMemory, ExternalSpec, MappedBuffer};
use devlib_vulkan::{
    Binary, BinaryHandle, BinarySpec, BufferRange, BufferUse, Exports, Image, ImageSpec, Memory,
    MemorySpec, Outside, Properties, Semaphore, Sharing, Use, abi,
};
use worldports::{Clock, DmaBuf, FdOf, SyncFile, World};
use worldports_host::Host;

use crate::card::{ARGUMENTS, Card, done, ok};
use crate::text::Text;

/// Vulkan's name for the pixels `draw.cu` writes, which is `Fourcc::XRGB8888`.
const FORMAT: abi::VkFormat = abi::VkFormat::B8G8R8A8_UNORM;

/// A picture's buffer, its image, and the recorded copy from one to the other.
///
/// A picture smaller than the image is drawn into the image's upper left corner. One drawing at a
/// time: the next may begin once the compositor has given the image back.
pub struct Picture {
    copy: abi::VkCommandBuffer,
    buffer: abi::VkBuffer,
    /// The text's cells, in pinned memory and on the GPU.
    page: *mut u32,
    cells: devlib_cuda::abi::CUdeviceptr,
    room: usize,

    pixels: MappedBuffer<Host>,
    _memory: Memory<Host>,
    ready: Semaphore<Host, Binary>,
    /// The size the copy is recorded for.
    recorded: (u32, u32),
    /// The turn of its last drawing.
    last: u64,
    image: Image<Host>,
    card: Rc<Card>,
}

impl Picture {
    /// A picture of one of `modifiers`, those the compositor takes: the driver picks.
    pub fn new(card: &Rc<Card>, width: u32, height: u32, modifiers: &[u64]) -> Self {
        let device = &card.device;
        let spec = ImageSpec {
            format: FORMAT,
            width,
            height,
            // It is read back only by the test that checks it.
            usage: abi::VkImageUsageFlags::TRANSFER_DST_BIT
                | abi::VkImageUsageFlags::TRANSFER_SRC_BIT,
            modifiers,
            exports: Exports::DMA_BUF,
            wanted: Properties::DEVICE_LOCAL,
        };
        let image = Image::new(device, spec).unwrap_or_else(|e| panic!("an image: {e}"));

        let size = u64::from(width) * u64::from(height) * 4;
        let memory = memory(card, size, Exports::OPAQUE_FD, Properties::DEVICE_LOCAL);
        let buffer = buffer(
            card,
            &memory,
            size,
            abi::VkExternalMemoryHandleTypeFlags::OPAQUE_FD_BIT,
        );
        let spec = ExternalSpec {
            fd: memory.export_opaque_fd().expect("exported"),
            size: memory.len(),
            dedicated: false,
        };
        // SAFETY: the opaque export of that many bytes on CUDA's own device, not dedicated.
        let external = unsafe { ExternalMemory::import_opaque_fd(&card.draw, &card.context, spec) }
            .expect("CUDA takes the buffer");
        let pixels = external
            .mapped_buffer(&card.draw, 0, size)
            .expect("a buffer over it");

        let room = Text::over(width, height).cells().len();
        let (mut page, mut cells) = (null_mut::<c_void>(), 0);
        {
            let _current = card.context.current().expect("current");
            // SAFETY: the context is current; the results are live for their stores.
            unsafe {
                ok(card.draw.cuMemHostAlloc(&raw mut page, room * 4, 0));
                ok(card.draw.cuMemAlloc_v2(&raw mut cells, room * 4));
            }
        }
        let only = Some(BinaryHandle::SyncFile);
        let spec = BinarySpec {
            exportable: true,
            only,
        };
        let ready = Semaphore::<_, Binary>::new(device, spec).expect("a semaphore");
        let copy = command(card);
        let picture = Self {
            copy,
            buffer,
            page: page.cast(),
            cells,
            room,
            pixels,
            _memory: memory,
            ready,
            recorded: (width, height),
            last: 0,
            image,
            card: Rc::clone(card),
        };
        picture.record();
        picture
    }

    /// The image's memory, for the compositor.
    pub fn dma_buf(&self) -> DmaBuf<FdOf<Host>> {
        self.image.memory().export_dma_buf().expect("exported")
    }

    /// The image.
    pub fn image(&self) -> &Image<Host> {
        &self.image
    }

    /// The layout the copy leaves the image in, for whoever reads it next.
    const LAYOUT: abi::VkImageLayout = abi::VkImageLayout::GENERAL;

    /// Records the copy; it is submitted for every drawing of its size.
    fn record(&self) {
        let (card, cmd) = (&self.card, self.copy);
        let range = BufferRange {
            buffer: self.buffer,
            offset: 0,
            size: abi::VK_WHOLE_SIZE,
            sharing: Sharing::Exclusive,
        };
        let transfer = abi::VkPipelineStageFlags2::ALL_TRANSFER_BIT;
        let read = Use {
            stages: transfer,
            access: abi::VkAccessFlags2::TRANSFER_READ_BIT,
        };
        let acquire = card
            .queue
            .acquire(range, Outside::Foreign, read)
            .expect("enabled");
        let release = card
            .queue
            .release(range, Outside::Foreign, read)
            .expect("enabled");
        let region = corner(self.recorded);
        begin(card, cmd);
        // What the image held is of no use, so it is not acquired: its old layout is none.
        let into = abi::VkImageMemoryBarrier2 {
            dstStageMask: transfer,
            dstAccessMask: abi::VkAccessFlags2::TRANSFER_WRITE_BIT,
            newLayout: abi::VkImageLayout::TRANSFER_DST_OPTIMAL,
            ..self.barrier()
        };
        barriers(card, cmd, &[acquire], &[into]);
        // SAFETY: the command buffer is recording; the buffer holds the image's rows, packed, and
        // the image is in the layout named. This value keeps both for as long as the commands.
        unsafe {
            card.record.vkCmdCopyBufferToImage(
                cmd,
                self.buffer,
                self.image.as_ptr(),
                into.newLayout,
                1,
                &raw const region,
            );
        }
        let out = abi::VkImageMemoryBarrier2 {
            srcStageMask: transfer,
            srcAccessMask: abi::VkAccessFlags2::TRANSFER_WRITE_BIT,
            oldLayout: into.newLayout,
            newLayout: Self::LAYOUT,
            srcQueueFamilyIndex: card.queue.family(),
            dstQueueFamilyIndex: abi::ApiConstants::QUEUE_FAMILY_FOREIGN.0,
            ..self.barrier()
        };
        barriers(card, cmd, &[release], &[out]);
        // SAFETY: the command buffer is recording.
        done(unsafe { card.record.vkEndCommandBuffer(cmd) });
    }

    /// A barrier over the whole image, whose sides are still to be named.
    fn barrier(&self) -> abi::VkImageMemoryBarrier2 {
        let ignored = abi::ApiConstants::QUEUE_FAMILY_IGNORED.0;
        abi::VkImageMemoryBarrier2 {
            srcQueueFamilyIndex: ignored,
            dstQueueFamilyIndex: ignored,
            image: self.image.as_ptr(),
            subresourceRange: abi::VkImageSubresourceRange {
                aspectMask: abi::VkImageAspectFlags::COLOR_BIT,
                levelCount: 1,
                layerCount: 1,
                ..abi::VkImageSubresourceRange::default()
            },
            ..abi::VkImageMemoryBarrier2::new()
        }
    }

    /// Draws `text` and copies it into the image: queued, and not waited for. `turn` is one more
    /// than the last drawing's on this card. The sync file is signalled once the image holds
    /// the picture; `None` where it already does.
    ///
    /// # Safety
    ///
    /// Nobody reads the image: the compositor has given it back, or never had it.
    pub unsafe fn draw(&mut self, turn: u64, text: &Text) -> Option<SyncFile<FdOf<Host>>> {
        // A picture the compositor gave back was ready before that, so its copy is done.
        let copied = self.card.copied.value().expect("a live device");
        assert!(copied >= self.last, "the last copy is done");
        self.last = turn;
        if text.size() != self.recorded {
            let (width, height) = text.size();
            assert!(width <= self.image.width() && height <= self.image.height());
            self.recorded = text.size();
            self.record();
        }
        // SAFETY: the caller's contract, which is this call's too.
        unsafe { self.queue_kernel(turn, text) };
        let card = &self.card;
        let after = [(card.drawn.as_ptr(), turn)];
        let signals = [(self.ready.as_ptr(), 0), (card.copied.as_ptr(), turn)];
        submit(card, self.copy, &after, &signals);
        // SAFETY: its signal was submitted just now, and all that it waits for before it.
        unsafe { self.ready.export_sync_file() }.expect("a sync file")
    }

    /// Queues the kernel alone, and the signal of `turn` after it.
    ///
    /// # Safety
    ///
    /// As [`draw`](Self::draw): the copy of the last drawing is done.
    unsafe fn queue_kernel(&mut self, turn: u64, text: &Text) {
        let (width, height) = text.size();
        let cells = text.cells();
        assert!(cells.len() <= self.room, "text no larger than the image");
        let card = &self.card;
        let _current = card.context.current().expect("current");
        // SAFETY: the page has room for as many cells, and the last copy out of it is done: a
        // drawing that read it came before the copy the caller says has ended.
        unsafe { core::ptr::copy_nonoverlapping(cells.as_ptr(), self.page, cells.len()) };
        let (mut out, mut from, mut font) = (self.pixels.ptr(), self.cells, card.font);
        let (left, top) = text.corner();
        // As the kernel names them: width, height; columns, rows, zoom, left, top.
        let mut size = [width, height];
        let mut layout = [text.columns(), text.rows(), text.zoom(), left, top];
        let [width_, height_] = size.each_mut().map(|n| (&raw mut *n).cast());
        let [columns, rows, zoom, left, top] = layout.each_mut().map(|n| (&raw mut *n).cast());
        let (out, from, font) = (&raw mut out, &raw mut from, &raw mut font);
        let mut arguments: [*mut c_void; ARGUMENTS] = [
            out.cast(),
            width_,
            height_,
            from.cast(),
            columns,
            rows,
            zoom,
            left,
            top,
            font.cast(),
        ];
        const BLOCK: u32 = 16;
        // SAFETY: the context is current. The page and the cells on the GPU hold `room` words. The
        // kernel's ten parameters are those named, copied before the call returns; it writes
        // `width * height` words, the length of `pixels`, and reads a cell for each pixel and the
        // font, all of which live until the stream is done (`drop` waits for it).
        unsafe {
            let bytes = cells.len() * 4;
            ok(card
                .draw
                .cuMemcpyHtoDAsync_v2(self.cells, self.page.cast(), bytes, card.stream));
            ok(card.draw.cuLaunchKernel(
                card.kernel,
                width.div_ceil(BLOCK),
                height.div_ceil(BLOCK),
                1,
                BLOCK,
                BLOCK,
                1,
                0,
                card.stream,
                arguments.as_mut_ptr(),
                null_mut(),
            ));
        }
        // SAFETY: the stream is the context's; the caller counts the turns up; the card keeps the
        // semaphore until the stream is done.
        unsafe { card.signals.signal(&card.draw, card.stream, turn) }.expect("queued");
    }

    /// Reads the image back, once the copy `after` tells of is done.
    pub fn read_back(&self, after: Option<SyncFile<FdOf<Host>>>) -> Vec<u32> {
        let card = &self.card;
        if let Some(after) = after {
            let deadline = Host.clock().now() + Duration::from_secs(5);
            let copied = after.wait_by(Host.os(), deadline).expect("polled");
            copied.expect("copied in time");
        }
        // Nothing is left to wait for, but Vulkan is not told of a sync file that was polled.
        card.idle();
        let size = u64::from(self.image.width()) * u64::from(self.image.height()) * 4;
        let seen = Properties::HOST_VISIBLE | Properties::HOST_COHERENT | Properties::HOST_CACHED;
        let host = memory(card, size, Exports::empty(), seen);
        let into = buffer(
            card,
            &host,
            size,
            abi::VkExternalMemoryHandleTypeFlags::empty(),
        );
        let cmd = command(card);
        begin(card, cmd);
        let ours = abi::VkImageMemoryBarrier2 {
            dstStageMask: abi::VkPipelineStageFlags2::ALL_TRANSFER_BIT,
            dstAccessMask: abi::VkAccessFlags2::TRANSFER_READ_BIT,
            oldLayout: Self::LAYOUT,
            newLayout: Self::LAYOUT,
            srcQueueFamilyIndex: abi::ApiConstants::QUEUE_FAMILY_FOREIGN.0,
            dstQueueFamilyIndex: card.queue.family(),
            ..self.barrier()
        };
        barriers(card, cmd, &[], &[ours]);
        let region = corner((self.image.width(), self.image.height()));
        // SAFETY: the command buffer is recording; the image is in that layout; the buffer holds
        // its rows, packed.
        unsafe {
            card.record.vkCmdCopyImageToBuffer(
                cmd,
                self.image.as_ptr(),
                Self::LAYOUT,
                into,
                1,
                &raw const region,
            );
        }
        let ignored = abi::ApiConstants::QUEUE_FAMILY_IGNORED.0;
        let to_host = abi::VkBufferMemoryBarrier2 {
            srcStageMask: abi::VkPipelineStageFlags2::ALL_TRANSFER_BIT,
            srcAccessMask: abi::VkAccessFlags2::TRANSFER_WRITE_BIT,
            dstStageMask: abi::VkPipelineStageFlags2::HOST_BIT,
            dstAccessMask: abi::VkAccessFlags2::HOST_READ_BIT,
            srcQueueFamilyIndex: ignored,
            dstQueueFamilyIndex: ignored,
            buffer: into,
            size: abi::VK_WHOLE_SIZE,
            ..abi::VkBufferMemoryBarrier2::new()
        };
        barriers(card, cmd, &[to_host], &[]);
        // SAFETY: the command buffer is recording.
        done(unsafe { card.record.vkEndCommandBuffer(cmd) });
        submit(card, cmd, &[], &[]);
        card.idle();
        let at = host.mapped().expect("mapped").cast::<u32>();
        let words = usize::try_from(size / 4).expect("a picture");
        // SAFETY: the mapping holds as many words, at a page's alignment; the work that wrote
        // them is done and was made visible to the host.
        let pixels = unsafe { core::slice::from_raw_parts(at.as_ptr(), words) }.to_vec();
        // SAFETY: the buffer is this call's, and no work on it is pending.
        unsafe {
            card.record
                .vkDestroyBuffer(card.device.as_ptr(), into, null())
        };
        pixels
    }

    /// How long the copy alone takes on the GPU, from submission to its sync file: the best of
    /// what `rounds` submissions show, sorted.
    ///
    /// # Safety
    ///
    /// As [`draw`](Self::draw).
    pub unsafe fn time_copies(&mut self, rounds: usize) -> Vec<Duration> {
        let mut times: Vec<Duration> = (0..rounds)
            .map(|_| {
                self.card.idle();
                let started = Host.clock().now();
                submit(&self.card, self.copy, &[], &[(self.ready.as_ptr(), 0)]);
                // SAFETY: its signal was submitted just now.
                let file = unsafe { self.ready.export_sync_file() }.expect("a sync file");
                if let Some(file) = file {
                    let deadline = started + Duration::from_secs(5);
                    while !file.signalled(Host.os()).expect("polled") {
                        assert!(Host.clock().now() < deadline, "copied in time");
                    }
                }
                Host.clock().now() - started
            })
            .collect();
        times.sort();
        times
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        self.card.idle();
        let card = &self.card;
        // SAFETY: no work is pending on the card. The compositor's view of the image is its own:
        // its dma-buf keeps the memory.
        unsafe {
            card.record
                .vkDestroyBuffer(card.device.as_ptr(), self.buffer, null())
        };
        let _current = card.context.current().expect("current");
        // SAFETY: as above; each was allocated once, by `new`.
        unsafe {
            ok(card.draw.cuMemFree_v2(self.cells));
            ok(card.draw.cuMemFreeHost(self.page.cast()));
        }
    }
}

/// The upper left corner of an image, its rows packed in a buffer.
fn corner((width, height): (u32, u32)) -> abi::VkBufferImageCopy {
    abi::VkBufferImageCopy {
        imageSubresource: abi::VkImageSubresourceLayers {
            aspectMask: abi::VkImageAspectFlags::COLOR_BIT,
            layerCount: 1,
            ..abi::VkImageSubresourceLayers::default()
        },
        imageExtent: abi::VkExtent3D {
            width,
            height,
            depth: 1,
        },
        ..abi::VkBufferImageCopy::default()
    }
}

/// Memory for a buffer of `size` bytes that transfers read and write.
fn memory(card: &Card, size: u64, exports: Exports, wanted: Properties) -> Memory<Host> {
    let device = &card.device;
    let asked = BufferUse {
        size,
        exports,
        ..BufferUse::storage()
    };
    let needs = device.buffer_requirements(&asked).expect("requirements");
    let types = &device.physical().facts().memory_types;
    let spec = MemorySpec {
        size: needs.size.max(size),
        memory_type: types.first(needs.memory_types, wanted).expect("a type"),
        exports,
        mapped: wanted.contains(Properties::HOST_VISIBLE),
    };
    Memory::new(device, spec).expect("memory")
}

/// A buffer over the first `size` bytes of `memory`.
fn buffer(
    card: &Card,
    memory: &Memory<Host>,
    size: u64,
    handles: abi::VkExternalMemoryHandleTypeFlags,
) -> abi::VkBuffer {
    let external = abi::VkExternalMemoryBufferCreateInfo {
        handleTypes: handles,
        ..abi::VkExternalMemoryBufferCreateInfo::new()
    };
    let info = abi::VkBufferCreateInfo {
        pNext: (&raw const external).cast(),
        size,
        usage: abi::VkBufferUsageFlags::STORAGE_BUFFER_BIT
            | abi::VkBufferUsageFlags::TRANSFER_SRC_BIT
            | abi::VkBufferUsageFlags::TRANSFER_DST_BIT,
        sharingMode: abi::VkSharingMode::EXCLUSIVE,
        ..abi::VkBufferCreateInfo::new()
    };
    let device = card.device.as_ptr();
    let mut buffer = null_mut();
    // SAFETY: the device is live, and the structures are for the call.
    done(unsafe {
        card.record
            .vkCreateBuffer(device, &raw const info, null(), &raw mut buffer)
    });
    let bind = abi::VkBindBufferMemoryInfo {
        buffer,
        memory: memory.as_ptr(),
        ..abi::VkBindBufferMemoryInfo::new()
    };
    // SAFETY: the buffer is new; the memory was made for one such, and is as long.
    done(unsafe { card.record.vkBindBufferMemory2(device, 1, &raw const bind) });
    buffer
}

/// A command buffer, freed with the card's pool.
fn command(card: &Card) -> abi::VkCommandBuffer {
    let info = abi::VkCommandBufferAllocateInfo {
        commandPool: card.pool,
        level: abi::VkCommandBufferLevel::PRIMARY,
        commandBufferCount: 1,
        ..abi::VkCommandBufferAllocateInfo::new()
    };
    let (device, mut cmd) = (card.device.as_ptr(), null_mut());
    // SAFETY: the pool is the card's; the structure and `cmd` are live for the call.
    done(unsafe {
        card.record
            .vkAllocateCommandBuffers(device, &raw const info, &raw mut cmd)
    });
    cmd
}

fn begin(card: &Card, cmd: abi::VkCommandBuffer) {
    let info = abi::VkCommandBufferBeginInfo::new();
    // SAFETY: the command buffer is new, or its work is done and its pool lets it begin again, and the structure is live for the call.
    done(unsafe { card.record.vkBeginCommandBuffer(cmd, &raw const info) });
}

fn barriers(
    card: &Card,
    cmd: abi::VkCommandBuffer,
    buffers: &[abi::VkBufferMemoryBarrier2],
    images: &[abi::VkImageMemoryBarrier2],
) {
    let dependency = abi::VkDependencyInfo {
        bufferMemoryBarrierCount: u32::try_from(buffers.len()).expect("few"),
        pBufferMemoryBarriers: buffers.as_ptr(),
        imageMemoryBarrierCount: u32::try_from(images.len()).expect("few"),
        pImageMemoryBarriers: images.as_ptr(),
        ..abi::VkDependencyInfo::new()
    };
    // SAFETY: the command buffer is recording; the barriers name live objects of the device.
    unsafe {
        card.record
            .vkCmdPipelineBarrier2(cmd, &raw const dependency)
    };
}

/// A semaphore, and a timeline's value.
type At = (abi::VkSemaphore, u64);

/// Submits an ended command buffer, after `waits`, to signal `signals`.
fn submit(card: &Card, cmd: abi::VkCommandBuffer, waits: &[At], signals: &[At]) {
    let at = |&(semaphore, value): &At| abi::VkSemaphoreSubmitInfo {
        semaphore,
        value,
        stageMask: abi::VkPipelineStageFlags2::ALL_COMMANDS_BIT,
        ..abi::VkSemaphoreSubmitInfo::new()
    };
    let waits: Vec<_> = waits.iter().map(at).collect();
    let signals: Vec<_> = signals.iter().map(at).collect();
    let command = abi::VkCommandBufferSubmitInfo {
        commandBuffer: cmd,
        ..abi::VkCommandBufferSubmitInfo::new()
    };
    let info = abi::VkSubmitInfo2 {
        waitSemaphoreInfoCount: u32::try_from(waits.len()).expect("few"),
        pWaitSemaphoreInfos: waits.as_ptr(),
        commandBufferInfoCount: 1,
        pCommandBufferInfos: &raw const command,
        signalSemaphoreInfoCount: u32::try_from(signals.len()).expect("few"),
        pSignalSemaphoreInfos: signals.as_ptr(),
        ..abi::VkSubmitInfo2::new()
    };
    // SAFETY: the queue is the card's, used from its one thread; the command buffer has ended and
    // is not pending (a picture's last copy is done before its next); all else is live.
    done(unsafe {
        card.record
            .vkQueueSubmit2(card.queue.as_ptr(), 1, &raw const info, null_mut())
    });
}

/// A Vulkan image as the compositor is told of it.
pub fn shown_as(image: &Image<Host>) -> devlib_wayland::ImageSpec {
    let mut planes = [None; 4];
    for (at, plane) in planes.iter_mut().zip(image.planes()) {
        *at = Some(devlib_wayland::Plane {
            offset: u32::try_from(plane.offset).expect("a picture's"),
            pitch: u32::try_from(plane.pitch).expect("a picture's"),
        });
    }
    devlib_wayland::ImageSpec {
        size: devlib_wayland::Size::new(image.width(), image.height()),
        format: devlib_wayland::Fourcc::XRGB8888,
        modifier: devlib_wayland::Modifier(image.modifier()),
        planes,
    }
}
