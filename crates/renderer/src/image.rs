//! 2D colour images with their own memory, which may be shared with another API.

use std::sync::Arc;

use ash::vk;

use crate::{Commands, Device, Result};

/// Where an image's memory comes from. The win32 variants need `VK_KHR_external_memory_win32`.
#[derive(Clone, Copy, Debug)]
pub enum Memory {
    Private,
    ImportWin32 {
        kind: vk::ExternalMemoryHandleTypeFlags,
        handle: vk::HANDLE,
    },
    ExportWin32 {
        kind: vk::ExternalMemoryHandleTypeFlags,
    },
}

/// For shared memory, all fields must equal those of the image on the other side.
#[derive(Clone, Copy, Debug)]
pub struct ImageDesc<'a> {
    pub format: vk::Format,
    pub extent: vk::Extent2D,
    pub usage: vk::ImageUsageFlags,
    /// Formats that views may have. More than one makes the image mutable.
    pub view_formats: &'a [vk::Format],
    pub memory: Memory,
}

pub struct Image {
    device: Arc<Device>,
    pub raw: vk::Image,
    pub memory: vk::DeviceMemory,
    pub view: vk::ImageView,
    pub format: vk::Format,
    pub extent: vk::Extent2D,
}

pub const COLOR_RANGE: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: 1,
    base_array_layer: 0,
    layer_count: 1,
};

impl Image {
    pub fn new(device: &Arc<Device>, desc: &ImageDesc) -> Result<Self> {
        let raw = &device.raw;
        // Made first, so that `Drop` cleans up if a later step fails. It accepts null handles.
        let mut image = Self {
            device: device.clone(),
            raw: vk::Image::null(),
            memory: vk::DeviceMemory::null(),
            view: vk::ImageView::null(),
            format: desc.format,
            extent: desc.extent,
        };

        let mut info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(desc.format)
            .extent(desc.extent.into())
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .usage(desc.usage);
        let mut formats = vk::ImageFormatListCreateInfo::default().view_formats(desc.view_formats);
        if desc.view_formats.len() > 1 {
            info = info
                .flags(vk::ImageCreateFlags::MUTABLE_FORMAT)
                .push_next(&mut formats);
        }
        let mut external = vk::ExternalMemoryImageCreateInfo::default();
        if let Memory::ImportWin32 { kind, .. } | Memory::ExportWin32 { kind } = desc.memory {
            external.handle_types = kind;
            info = info.push_next(&mut external);
        }

        unsafe {
            image.raw = raw.create_image(&info, None)?;
            let requirements = raw.get_image_memory_requirements(image.raw);
            // Shared memory is always dedicated, on both sides.
            let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image.raw);
            let mut info = vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(device.memory_type(
                    requirements.memory_type_bits,
                    vk::MemoryPropertyFlags::DEVICE_LOCAL,
                )?)
                .push_next(&mut dedicated);
            let (mut import, mut export);
            match desc.memory {
                Memory::Private => {}
                Memory::ImportWin32 { kind, handle } => {
                    import = vk::ImportMemoryWin32HandleInfoKHR::default()
                        .handle_type(kind)
                        .handle(handle);
                    info = info.push_next(&mut import);
                }
                Memory::ExportWin32 { kind } => {
                    export = vk::ExportMemoryAllocateInfo::default().handle_types(kind);
                    info = info.push_next(&mut export);
                }
            }
            image.memory = raw.allocate_memory(&info, None)?;
            raw.bind_image_memory(image.raw, image.memory, 0)?;

            let info = vk::ImageViewCreateInfo::default()
                .image(image.raw)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(desc.format)
                .subresource_range(COLOR_RANGE);
            image.view = raw.create_image_view(&info, None)?;
        }
        Ok(image)
    }

    /// Reads an image back as tightly packed 4-byte pixels. It must be in the `GENERAL` layout.
    /// Waits for the GPU, so this is for tests and tools.
    pub fn read(&self) -> Result<Vec<u8>> {
        let raw = &self.device.raw;
        let size = u64::from(self.extent.width) * u64::from(self.extent.height) * 4;
        let mut commands = Commands::new(&self.device)?;
        unsafe {
            let info = vk::BufferCreateInfo::default()
                .size(size)
                .usage(vk::BufferUsageFlags::TRANSFER_DST);
            let buffer = raw.create_buffer(&info, None)?;
            let mut memory = vk::DeviceMemory::null();
            let result = (|| {
                let requirements = raw.get_buffer_memory_requirements(buffer);
                let flags =
                    vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
                let info = vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(
                        self.device
                            .memory_type(requirements.memory_type_bits, flags)?,
                    );
                memory = raw.allocate_memory(&info, None)?;
                raw.bind_buffer_memory(buffer, memory, 0)?;
                commands.submit(|commands| self.copy_to_buffer(commands, buffer))?;
                commands.wait()?;
                let data = raw.map_memory(memory, 0, size, vk::MemoryMapFlags::empty())?;
                Ok(std::slice::from_raw_parts(data.cast::<u8>(), size as usize).to_vec())
            })();
            raw.destroy_buffer(buffer, None);
            raw.free_memory(memory, None);
            result
        }
    }

    unsafe fn copy_to_buffer(&self, commands: vk::CommandBuffer, buffer: vk::Buffer) {
        let raw = &self.device.raw;
        let before = [vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::COPY)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_READ)];
        let after = [vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::HOST)
            .dst_access_mask(vk::AccessFlags2::HOST_READ)];
        let region = vk::BufferImageCopy::default()
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            })
            .image_extent(self.extent.into());
        unsafe {
            raw.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().memory_barriers(&before),
            );
            raw.cmd_copy_image_to_buffer(
                commands,
                self.raw,
                vk::ImageLayout::GENERAL,
                buffer,
                &[region],
            );
            raw.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().memory_barriers(&after),
            );
        }
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        let raw = &self.device.raw;
        unsafe {
            raw.destroy_image_view(self.view, None);
            raw.destroy_image(self.raw, None);
            raw.free_memory(self.memory, None);
        }
    }
}
