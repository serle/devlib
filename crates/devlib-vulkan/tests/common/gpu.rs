//! What the hardware lanes record and submit, through a device's own table: rows no owner here
//! covers (buffers, a command pool, the fill, the copy, the barrier, the submission), as a
//! consumer uses them.

#![allow(dead_code, reason = "each lane uses part of it")]

use core::ptr::{null, null_mut};
use std::cell::RefCell;

use devlib_vulkan::{Bound, Device, Image, Memory, Queue, abi};
use worldports_host::Host;

/// The rows a lane records and submits with.
#[devlib::table(library = devlib_vulkan::Vulkan, per_handle(handle = abi::VkDevice))]
pub struct Record {
    vkCreateBuffer: _,
    vkDestroyBuffer: _,
    vkBindBufferMemory2: _,
    vkCreateCommandPool: _,
    vkDestroyCommandPool: _,
    vkAllocateCommandBuffers: _,
    vkBeginCommandBuffer: _,
    vkEndCommandBuffer: _,
    vkCmdPipelineBarrier2: _,
    vkCmdFillBuffer: _,
    vkCmdCopyBuffer: _,
    vkCmdCopyBufferToImage: _,
    vkCmdCopyImageToBuffer: _,
    vkQueueSubmit2: _,
    vkQueueWaitIdle: _,
}

/// A device, its queue 0 of family 0, a command pool, and the buffers made on it: destroyed,
/// after the queue is idle, when dropped.
pub struct Gpu {
    pub device: Device<Host>,
    pub queue: Queue<Host>,
    pub record: Bound<Host, Record>,
    pool: abi::VkCommandPool,
    buffers: RefCell<Vec<abi::VkBuffer>>,
}

/// A semaphore and the value a submission waits for or signals (ignored for a binary one).
pub type At = (abi::VkSemaphore, u64);

impl Gpu {
    pub fn new(device: Device<Host>) -> Self {
        let queue = device.queue(0, 0).expect("queue 0 of family 0");
        let record = device.table::<Record>().expect("the recording rows");
        let info = abi::VkCommandPoolCreateInfo {
            queueFamilyIndex: 0,
            ..abi::VkCommandPoolCreateInfo::new()
        };
        let mut pool = null_mut();
        // SAFETY: the device is live; the structure and `pool` are live for the call.
        let code = unsafe {
            record.vkCreateCommandPool(device.as_ptr(), &raw const info, null(), &raw mut pool)
        };
        assert!(!code.failed(), "{code}");
        Self {
            device,
            queue,
            record,
            pool,
            buffers: RefCell::new(Vec::new()),
        }
    }

    /// A buffer of `size` bytes over `memory` at offset 0, made for transfers and storage,
    /// importable or exportable as `handles`.
    pub fn buffer(
        &self,
        memory: &Memory<Host>,
        size: u64,
        handles: abi::VkExternalMemoryHandleTypeFlags,
        sharing: abi::VkSharingMode,
    ) -> abi::VkBuffer {
        let external = abi::VkExternalMemoryBufferCreateInfo {
            handleTypes: handles,
            ..abi::VkExternalMemoryBufferCreateInfo::new()
        };
        let info = abi::VkBufferCreateInfo {
            pNext: if handles == abi::VkExternalMemoryHandleTypeFlags::empty() {
                null()
            } else {
                (&raw const external).cast()
            },
            size,
            usage: abi::VkBufferUsageFlags::STORAGE_BUFFER_BIT
                | abi::VkBufferUsageFlags::TRANSFER_SRC_BIT
                | abi::VkBufferUsageFlags::TRANSFER_DST_BIT,
            sharingMode: sharing,
            ..abi::VkBufferCreateInfo::new()
        };
        let d = self.device.as_ptr();
        let mut buffer = null_mut();
        // SAFETY: the device is live; the structures are live for the call.
        let code = unsafe {
            self.record
                .vkCreateBuffer(d, &raw const info, null(), &raw mut buffer)
        };
        assert!(!code.failed(), "vkCreateBuffer: {code}");
        let bind = abi::VkBindBufferMemoryInfo {
            buffer,
            memory: memory.as_ptr(),
            memoryOffset: 0,
            ..abi::VkBindBufferMemoryInfo::new()
        };
        // SAFETY: the buffer is new and unbound; the memory is live, at least `size` bytes, of
        // a type the buffer allows (the lanes pick it so).
        let code = unsafe { self.record.vkBindBufferMemory2(d, 1, &raw const bind) };
        assert!(!code.failed(), "vkBindBufferMemory2: {code}");
        self.buffers.borrow_mut().push(buffer);
        buffer
    }

    /// A primary command buffer of the pool, recording, for one submission.
    pub fn begin(&self) -> abi::VkCommandBuffer {
        let info = abi::VkCommandBufferAllocateInfo {
            commandPool: self.pool,
            level: abi::VkCommandBufferLevel::PRIMARY,
            commandBufferCount: 1,
            ..abi::VkCommandBufferAllocateInfo::new()
        };
        let mut cmd = null_mut();
        // SAFETY: the pool is this value's; the structure and `cmd` are live for the call.
        let code = unsafe {
            self.record.vkAllocateCommandBuffers(
                self.device.as_ptr(),
                &raw const info,
                &raw mut cmd,
            )
        };
        assert!(!code.failed(), "{code}");
        let begin = abi::VkCommandBufferBeginInfo {
            flags: abi::VkCommandBufferUsageFlags::ONE_TIME_SUBMIT_BIT,
            ..abi::VkCommandBufferBeginInfo::new()
        };
        // SAFETY: the command buffer is new.
        let code = unsafe { self.record.vkBeginCommandBuffer(cmd, &raw const begin) };
        assert!(!code.failed(), "{code}");
        cmd
    }

    /// Records a fill of `size` bytes at `offset` with `word`.
    pub fn fill(
        &self,
        cmd: abi::VkCommandBuffer,
        buffer: abi::VkBuffer,
        offset: u64,
        size: u64,
        word: u32,
    ) {
        // SAFETY: the command buffer is recording; the buffer is live and the range inside it.
        unsafe { self.record.vkCmdFillBuffer(cmd, buffer, offset, size, word) };
    }

    /// Records a copy of `size` bytes from offset 0 of `src` to offset 0 of `dst`.
    pub fn copy(
        &self,
        cmd: abi::VkCommandBuffer,
        src: abi::VkBuffer,
        dst: abi::VkBuffer,
        size: u64,
    ) {
        let region = abi::VkBufferCopy {
            srcOffset: 0,
            dstOffset: 0,
            size,
        };
        // SAFETY: the command buffer is recording; both buffers are live and hold `size`.
        unsafe {
            self.record
                .vkCmdCopyBuffer(cmd, src, dst, 1, &raw const region)
        };
    }

    /// Records the buffer barriers `barriers`.
    pub fn barrier(&self, cmd: abi::VkCommandBuffer, barriers: &[abi::VkBufferMemoryBarrier2]) {
        let dependency = abi::VkDependencyInfo {
            bufferMemoryBarrierCount: u32::try_from(barriers.len()).expect("few"),
            pBufferMemoryBarriers: barriers.as_ptr(),
            ..abi::VkDependencyInfo::new()
        };
        // SAFETY: the command buffer is recording; the barriers name live buffers of the device.
        unsafe {
            self.record
                .vkCmdPipelineBarrier2(cmd, &raw const dependency)
        };
    }

    /// Records a barrier that moves the whole of `image` from one layout to the next, after
    /// `before`'s access and before `after`'s, both by transfers.
    pub fn lay_out(
        &self,
        cmd: abi::VkCommandBuffer,
        image: &Image<Host>,
        (from, before): (abi::VkImageLayout, abi::VkAccessFlags2),
        (to, after): (abi::VkImageLayout, abi::VkAccessFlags2),
    ) {
        let ignored = abi::ApiConstants::QUEUE_FAMILY_IGNORED.0;
        let barrier = abi::VkImageMemoryBarrier2 {
            srcStageMask: abi::VkPipelineStageFlags2::ALL_TRANSFER_BIT,
            srcAccessMask: before,
            dstStageMask: abi::VkPipelineStageFlags2::ALL_TRANSFER_BIT,
            dstAccessMask: after,
            oldLayout: from,
            newLayout: to,
            srcQueueFamilyIndex: ignored,
            dstQueueFamilyIndex: ignored,
            image: image.as_ptr(),
            subresourceRange: abi::VkImageSubresourceRange {
                aspectMask: abi::VkImageAspectFlags::COLOR_BIT,
                levelCount: 1,
                layerCount: 1,
                ..abi::VkImageSubresourceRange::default()
            },
            ..abi::VkImageMemoryBarrier2::new()
        };
        let dependency = abi::VkDependencyInfo {
            imageMemoryBarrierCount: 1,
            pImageMemoryBarriers: &raw const barrier,
            ..abi::VkDependencyInfo::new()
        };
        // SAFETY: the command buffer is recording; the image is live and of the device.
        unsafe {
            self.record
                .vkCmdPipelineBarrier2(cmd, &raw const dependency)
        };
    }

    /// The whole of `image`, its rows packed in a buffer from `offset` on.
    pub fn whole(image: &Image<Host>, offset: u64) -> abi::VkBufferImageCopy {
        abi::VkBufferImageCopy {
            bufferOffset: offset,
            imageSubresource: abi::VkImageSubresourceLayers {
                aspectMask: abi::VkImageAspectFlags::COLOR_BIT,
                layerCount: 1,
                ..abi::VkImageSubresourceLayers::default()
            },
            imageExtent: abi::VkExtent3D {
                width: image.width(),
                height: image.height(),
                depth: 1,
            },
            ..abi::VkBufferImageCopy::default()
        }
    }

    /// Records what makes the transfers' writes to `buffer` visible to the host.
    pub fn to_host(&self, cmd: abi::VkCommandBuffer, buffer: abi::VkBuffer) {
        let ignored = abi::ApiConstants::QUEUE_FAMILY_IGNORED.0;
        self.barrier(
            cmd,
            &[abi::VkBufferMemoryBarrier2 {
                srcStageMask: abi::VkPipelineStageFlags2::ALL_TRANSFER_BIT,
                srcAccessMask: abi::VkAccessFlags2::TRANSFER_WRITE_BIT,
                dstStageMask: abi::VkPipelineStageFlags2::HOST_BIT,
                dstAccessMask: abi::VkAccessFlags2::HOST_READ_BIT,
                srcQueueFamilyIndex: ignored,
                dstQueueFamilyIndex: ignored,
                buffer,
                offset: 0,
                size: abi::VK_WHOLE_SIZE,
                ..abi::VkBufferMemoryBarrier2::new()
            }],
        );
    }

    /// Ends `cmd` and submits it on the queue, waiting for `waits` and signalling `signals`.
    pub fn submit(&self, cmd: abi::VkCommandBuffer, waits: &[At], signals: &[At]) {
        // SAFETY: the command buffer is recording.
        let code = unsafe { self.record.vkEndCommandBuffer(cmd) };
        assert!(!code.failed(), "{code}");
        let infos = |list: &[At]| -> Vec<abi::VkSemaphoreSubmitInfo> {
            list.iter()
                .map(|&(semaphore, value)| abi::VkSemaphoreSubmitInfo {
                    semaphore,
                    value,
                    stageMask: abi::VkPipelineStageFlags2::ALL_COMMANDS_BIT,
                    ..abi::VkSemaphoreSubmitInfo::new()
                })
                .collect()
        };
        let (waits, signals) = (infos(waits), infos(signals));
        let command = abi::VkCommandBufferSubmitInfo {
            commandBuffer: cmd,
            ..abi::VkCommandBufferSubmitInfo::new()
        };
        let submit = abi::VkSubmitInfo2 {
            waitSemaphoreInfoCount: u32::try_from(waits.len()).expect("few"),
            pWaitSemaphoreInfos: waits.as_ptr(),
            commandBufferInfoCount: 1,
            pCommandBufferInfos: &raw const command,
            signalSemaphoreInfoCount: u32::try_from(signals.len()).expect("few"),
            pSignalSemaphoreInfos: signals.as_ptr(),
            ..abi::VkSubmitInfo2::new()
        };
        // SAFETY: the queue is this value's, used from this thread; the command buffer has
        // ended; the semaphores are live; every structure is live for the call.
        let code = unsafe {
            self.record
                .vkQueueSubmit2(self.queue.as_ptr(), 1, &raw const submit, null_mut())
        };
        assert!(!code.failed(), "vkQueueSubmit2: {code}");
    }

    /// Waits for the queue to be idle.
    pub fn idle(&self) {
        // SAFETY: the queue is this value's.
        let code = unsafe { self.record.vkQueueWaitIdle(self.queue.as_ptr()) };
        assert!(!code.failed(), "{code}");
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        self.idle();
        let d = self.device.as_ptr();
        for buffer in self.buffers.borrow_mut().drain(..) {
            // SAFETY: the buffer is this value's and no work on it is pending (the queue is idle).
            unsafe { self.record.vkDestroyBuffer(d, buffer, null()) };
        }
        // SAFETY: as above; destroying the pool frees its command buffers.
        unsafe { self.record.vkDestroyCommandPool(d, self.pool, null()) };
    }
}
