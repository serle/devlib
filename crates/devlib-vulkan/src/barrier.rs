//! A buffer range's hand-over to another API or device, and its return: the
//! `VkBufferMemoryBarrier2` a queue records to release a range to [`Outside`], or to acquire it
//! back. devlib builds the barriers and never records them.

use worldports::{Call, World};

use crate::abi;
use crate::catalogue::vkCmdPipelineBarrier2;
use crate::device::{QUEUE_FAMILY_FOREIGN, Queue};
use crate::error::{CallError, Refusal};

/// Whether one queue family owns a buffer at a time, or all the device's families at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sharing {
    /// One family at a time (`VK_SHARING_MODE_EXCLUSIVE`): a transfer names it on the near side.
    Exclusive,
    /// All the device's families (`VK_SHARING_MODE_CONCURRENT`): only the far side changes.
    Concurrent,
}

/// A range of a buffer, and how the buffer was made to be shared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferRange {
    /// The buffer, which the caller made on the queue's device and keeps alive while a barrier
    /// over it is recorded.
    pub buffer: abi::VkBuffer,
    /// The range's first byte.
    pub offset: u64,
    /// Its length, or `VK_WHOLE_SIZE`.
    pub size: u64,
    /// The buffer's sharing mode.
    pub sharing: Sharing,
}

/// What the queue's own side does just before a release or just after an acquire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Use {
    /// The pipeline stages.
    pub stages: abi::VkPipelineStageFlags2,
    /// The accesses.
    pub access: abi::VkAccessFlags2,
}

/// Where a range goes to, or comes back from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outside {
    /// `VK_QUEUE_FAMILY_EXTERNAL`: another Vulkan instance or device object on this GPU, with
    /// the same device and driver UUIDs.
    External,
    /// `VK_QUEUE_FAMILY_FOREIGN_EXT`: anything else (`VK_EXT_queue_family_foreign`): another
    /// API on this GPU (a CUDA context is foreign, not external), a network card, another
    /// device.
    Foreign,
}

impl Outside {
    fn family(self) -> u32 {
        match self {
            Self::External => abi::ApiConstants::QUEUE_FAMILY_EXTERNAL.0,
            Self::Foreign => abi::ApiConstants::QUEUE_FAMILY_FOREIGN.0,
        }
    }
}

impl<W: World> Queue<W> {
    /// The barrier that releases `range` to `to`, after the queue's own `before`: only its
    /// source half is filled (the far half is the other party's, which Vulkan cannot see, and
    /// is written `NONE`). The caller records it with `vkCmdPipelineBarrier2` on this queue, and
    /// the other side acquires the range before using it.
    ///
    /// # Errors
    ///
    /// For `Outside::Foreign`: `NotOffered` where the physical device does not offer
    /// `VK_EXT_queue_family_foreign`, `NotEnabled` where it does but the device was made
    /// without it.
    pub fn release(
        &self,
        range: BufferRange,
        to: Outside,
        before: Use,
    ) -> Result<abi::VkBufferMemoryBarrier2, CallError> {
        let (near, far) = self.families(range, to)?;
        Ok(abi::VkBufferMemoryBarrier2 {
            srcStageMask: before.stages,
            srcAccessMask: before.access,
            dstStageMask: abi::VkPipelineStageFlags2::NONE,
            dstAccessMask: abi::VkAccessFlags2::NONE,
            srcQueueFamilyIndex: near,
            dstQueueFamilyIndex: far,
            buffer: range.buffer,
            offset: range.offset,
            size: range.size,
            ..abi::VkBufferMemoryBarrier2::new()
        })
    }

    /// The barrier that acquires `range` from `from`, before the queue's own `after`: only its
    /// destination half is filled. The caller records it on this queue after the other side
    /// released the range and before the work that uses it.
    ///
    /// # Errors
    ///
    /// As [`release`](Self::release).
    pub fn acquire(
        &self,
        range: BufferRange,
        from: Outside,
        after: Use,
    ) -> Result<abi::VkBufferMemoryBarrier2, CallError> {
        let (near, far) = self.families(range, from)?;
        Ok(abi::VkBufferMemoryBarrier2 {
            srcStageMask: abi::VkPipelineStageFlags2::NONE,
            srcAccessMask: abi::VkAccessFlags2::NONE,
            dstStageMask: after.stages,
            dstAccessMask: after.access,
            srcQueueFamilyIndex: far,
            dstQueueFamilyIndex: near,
            buffer: range.buffer,
            offset: range.offset,
            size: range.size,
            ..abi::VkBufferMemoryBarrier2::new()
        })
    }

    /// The near family (this queue's for an exclusive range, `IGNORED` for a concurrent one) and
    /// the far one.
    fn families(&self, range: BufferRange, outside: Outside) -> Result<(u32, u32), CallError> {
        if outside == Outside::Foreign && !self.device().extensions().queue_family_foreign {
            let why = if self
                .device()
                .physical()
                .facts()
                .offers(QUEUE_FAMILY_FOREIGN)
            {
                Refusal::NotEnabled(QUEUE_FAMILY_FOREIGN)
            } else {
                Refusal::NotOffered(QUEUE_FAMILY_FOREIGN)
            };
            return Err(CallError::new(vkCmdPipelineBarrier2::ENTRY, why));
        }
        let near = match range.sharing {
            Sharing::Exclusive => self.family(),
            Sharing::Concurrent => abi::ApiConstants::QUEUE_FAMILY_IGNORED.0,
        };
        Ok((near, outside.family()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_families_are_the_registrys_numbers() {
        assert_eq!(Outside::External.family(), !1);
        assert_eq!(Outside::Foreign.family(), !2);
        assert_eq!(abi::ApiConstants::QUEUE_FAMILY_IGNORED.0, !0);
    }
}
