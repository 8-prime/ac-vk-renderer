//! One reusable command buffer and the fence that tells when the GPU is done with it.

use std::sync::Arc;

use ash::vk;

use crate::{Device, Result};

pub struct Commands {
    device: Arc<Device>,
    pool: vk::CommandPool,
    buffer: vk::CommandBuffer,
    fence: vk::Fence,
    pending: bool,
}

impl Commands {
    pub fn new(device: &Arc<Device>) -> Result<Self> {
        let raw = &device.raw;
        // Made first, so that `Drop` cleans up if a later step fails. It accepts null handles.
        let mut commands = Self {
            device: device.clone(),
            pool: vk::CommandPool::null(),
            buffer: vk::CommandBuffer::null(),
            fence: vk::Fence::null(),
            pending: false,
        };
        unsafe {
            let info = vk::CommandPoolCreateInfo::default().queue_family_index(device.queue_family);
            commands.pool = raw.create_command_pool(&info, None)?;
            let info = vk::CommandBufferAllocateInfo::default()
                .command_pool(commands.pool)
                .command_buffer_count(1);
            commands.buffer = raw.allocate_command_buffers(&info)?[0];
            commands.fence = raw.create_fence(&vk::FenceCreateInfo::default(), None)?;
        }
        Ok(commands)
    }

    /// Records and submits. Waits first if the previous submission is still running. If `record`
    /// fails, nothing is submitted.
    pub fn submit(&mut self, record: impl FnOnce(vk::CommandBuffer) -> Result<()>) -> Result<()> {
        self.submit_between(&[], &[], record)
    }

    /// Like `submit`. The GPU waits for the first semaphores before, and signals the others after.
    pub fn submit_between(
        &mut self,
        wait: &[vk::SemaphoreSubmitInfo],
        signal: &[vk::SemaphoreSubmitInfo],
        record: impl FnOnce(vk::CommandBuffer) -> Result<()>,
    ) -> Result<()> {
        self.wait()?;
        let raw = &self.device.raw;
        unsafe {
            raw.reset_command_pool(self.pool, vk::CommandPoolResetFlags::empty())?;
            let info = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            raw.begin_command_buffer(self.buffer, &info)?;
            record(self.buffer)?;
            raw.end_command_buffer(self.buffer)?;
        }
        let buffers = [vk::CommandBufferSubmitInfo::default().command_buffer(self.buffer)];
        let info = vk::SubmitInfo2::default()
            .wait_semaphore_infos(wait)
            .command_buffer_infos(&buffers)
            .signal_semaphore_infos(signal);
        self.device.submit(&info, self.fence)?;
        self.pending = true;
        Ok(())
    }

    /// Waits on the CPU until the last submission is done.
    pub fn wait(&mut self) -> Result<()> {
        /// Software drivers need seconds for a frame that captures reflections.
        const TIMEOUT_NS: u64 = 60_000_000_000;
        if self.pending {
            let raw = &self.device.raw;
            unsafe {
                raw.wait_for_fences(&[self.fence], true, TIMEOUT_NS)?;
                raw.reset_fences(&[self.fence])?;
            }
            self.pending = false;
        }
        Ok(())
    }
}

impl Drop for Commands {
    fn drop(&mut self) {
        let _ = self.wait();
        unsafe {
            self.device.raw.destroy_fence(self.fence, None);
            self.device.raw.destroy_command_pool(self.pool, None);
        }
    }
}
