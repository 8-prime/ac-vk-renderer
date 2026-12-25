//! Buffers with their own memory.

use std::sync::Arc;

use ash::vk;

use crate::{Device, Result};

pub(crate) struct Buffer {
    device: Arc<Device>,
    pub raw: vk::Buffer,
    memory: vk::DeviceMemory,
    pub size: u64,
    host_visible: bool,
    /// 0 without `SHADER_DEVICE_ADDRESS`.
    pub address: vk::DeviceAddress,
}

/// Types that can be copied to the GPU as they are.
///
/// # Safety
/// The type must be `repr(C)` or a number, and must have no padding.
pub(crate) unsafe trait Plain: Copy {}

unsafe impl Plain for u8 {}
unsafe impl Plain for u32 {}
unsafe impl Plain for [glam::Vec4; 3] {}

pub(crate) fn bytes<T: Plain>(data: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(data.as_ptr().cast(), size_of_val(data)) }
}

impl Buffer {
    /// In the GPU's own memory.
    pub fn new(device: &Arc<Device>, size: u64, usage: vk::BufferUsageFlags) -> Result<Self> {
        Self::with_memory(device, size, usage, false)
    }

    /// In memory that `read` can reach.
    pub fn host(device: &Arc<Device>, size: u64, usage: vk::BufferUsageFlags) -> Result<Self> {
        Self::with_memory(device, size, usage, true)
    }

    /// In memory that `read` can reach, with `data` in it, as a source for copies.
    pub fn staging(device: &Arc<Device>, data: &[u8]) -> Result<Self> {
        let size = data.len() as u64;
        let buffer = Self::host(device, size, vk::BufferUsageFlags::TRANSFER_SRC)?;
        let flags = vk::MemoryMapFlags::empty();
        unsafe {
            let memory = device.raw.map_memory(buffer.memory, 0, size, flags)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), memory.cast(), data.len());
            device.raw.unmap_memory(buffer.memory);
        }
        Ok(buffer)
    }

    fn with_memory(
        device: &Arc<Device>,
        size: u64,
        usage: vk::BufferUsageFlags,
        host_visible: bool,
    ) -> Result<Self> {
        let raw = &device.raw;
        // Made first, so that `Drop` cleans up if a later step fails. It accepts null handles.
        let mut buffer = Self {
            device: device.clone(),
            raw: vk::Buffer::null(),
            memory: vk::DeviceMemory::null(),
            size,
            host_visible,
            address: 0,
        };
        let flags = if host_visible {
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT
        } else {
            vk::MemoryPropertyFlags::DEVICE_LOCAL
        };
        unsafe {
            let info = vk::BufferCreateInfo::default().size(size).usage(usage);
            buffer.raw = raw.create_buffer(&info, None)?;
            let requirements = raw.get_buffer_memory_requirements(buffer.raw);
            let mut info = vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(device.memory_type(requirements.memory_type_bits, flags)?);
            let has_address = usage.contains(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS);
            let mut address = vk::MemoryAllocateFlagsInfo::default()
                .flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
            if has_address {
                info = info.push_next(&mut address);
            }
            buffer.memory = raw.allocate_memory(&info, None)?;
            raw.bind_buffer_memory(buffer.raw, buffer.memory, 0)?;
            if has_address {
                let info = vk::BufferDeviceAddressInfo::default().buffer(buffer.raw);
                buffer.address = raw.get_buffer_device_address(&info);
            }
        }
        Ok(buffer)
    }

    /// The GPU must be done with the buffer.
    pub fn read(&self) -> Result<Vec<u8>> {
        if !self.host_visible {
            return Err("the buffer is not host visible".into());
        }
        let raw = &self.device.raw;
        unsafe {
            let data = raw.map_memory(self.memory, 0, self.size, vk::MemoryMapFlags::empty())?;
            let bytes = std::slice::from_raw_parts(data.cast::<u8>(), self.size as usize).to_vec();
            raw.unmap_memory(self.memory);
            Ok(bytes)
        }
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            self.device.raw.destroy_buffer(self.raw, None);
            self.device.raw.free_memory(self.memory, None);
        }
    }
}
