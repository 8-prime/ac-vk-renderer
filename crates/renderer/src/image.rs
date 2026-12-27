//! Images with their own memory, which may be shared with another API.

use std::sync::Arc;

use ash::vk;

use crate::buffer::Buffer;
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

/// The default is an image of one level, layer and sample in private memory. Format, size and usage
/// must be given. For shared memory, all fields must equal those of the image on the other side.
#[derive(Clone, Copy, Debug)]
pub struct ImageDesc<'a> {
    pub format: vk::Format,
    pub extent: vk::Extent2D,
    /// More than one makes it a 3D image.
    pub depth: u32,
    /// Mip levels.
    pub levels: u32,
    /// More than one makes the view an array.
    pub layers: u32,
    /// The 6 layers are the sides of a cube.
    pub cube: bool,
    pub samples: u32,
    pub usage: vk::ImageUsageFlags,
    /// Formats that views may have. More than one makes the image mutable.
    pub view_formats: &'a [vk::Format],
    pub memory: Memory,
}

impl Default for ImageDesc<'_> {
    fn default() -> Self {
        Self {
            format: vk::Format::UNDEFINED,
            extent: vk::Extent2D::default(),
            depth: 1,
            levels: 1,
            layers: 1,
            cube: false,
            samples: 1,
            usage: vk::ImageUsageFlags::empty(),
            view_formats: &[],
            memory: Memory::Private,
        }
    }
}

/// Usages that write single levels and layers.
const PART_USAGES: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::STORAGE.as_raw()
        | vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw()
        | vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT.as_raw(),
);

/// Memory for several images.
struct Block {
    device: Arc<Device>,
    memory: vk::DeviceMemory,
}

impl Drop for Block {
    fn drop(&mut self) {
        unsafe { self.device.raw.free_memory(self.memory, None) };
    }
}

pub struct Image {
    device: Arc<Device>,
    pub raw: vk::Image,
    /// Null if it shares a block with others.
    pub memory: vk::DeviceMemory,
    /// Freed after the image.
    block: Option<Arc<Block>>,
    /// Of the whole image.
    pub view: vk::ImageView,
    /// One view for each level of each layer, if there are several.
    pub(crate) parts: Vec<vk::ImageView>,
    pub format: vk::Format,
    pub extent: vk::Extent2D,
    pub(crate) depth: u32,
    range: vk::ImageSubresourceRange,
}

impl Image {
    pub fn new(device: &Arc<Device>, desc: &ImageDesc) -> Result<Self> {
        let raw = &device.raw;
        let mut image = Self::without_memory(device, desc)?;
        unsafe {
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
        }
        image.add_views(desc)?;
        Ok(image)
    }

    /// Many images in private memory, in a few large allocations. Drivers allow only some thousands of those.
    pub(crate) fn in_blocks(device: &Arc<Device>, descs: &[ImageDesc]) -> Result<Vec<Self>> {
        /// In bytes. An image that is larger has a block of its own.
        const SIZE: u64 = 64 << 20;
        let raw = &device.raw;
        let images = descs.iter().map(|desc| Self::without_memory(device, desc));
        let mut images = images.collect::<Result<Vec<_>>>()?;
        struct Plan {
            size: u64,
            /// The types of memory that will do.
            types: u32,
            /// The index and place of each image.
            places: Vec<(usize, u64)>,
        }
        let mut blocks: Vec<Plan> = Vec::new();
        for (i, image) in images.iter().enumerate() {
            let needs = unsafe { raw.get_image_memory_requirements(image.raw) };
            let place = blocks.last().and_then(|block| {
                let start = block.size.next_multiple_of(needs.alignment);
                let fits = start + needs.size <= SIZE && block.types & needs.memory_type_bits != 0;
                fits.then_some(start)
            });
            let start = place.unwrap_or_else(|| {
                blocks.push(Plan {
                    size: 0,
                    types: u32::MAX,
                    places: Vec::new(),
                });
                0
            });
            let block = blocks.last_mut().expect("just added");
            block.size = start + needs.size;
            block.types &= needs.memory_type_bits;
            block.places.push((i, start));
        }
        for plan in blocks {
            let kind = device.memory_type(plan.types, vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
            let info = vk::MemoryAllocateInfo::default()
                .allocation_size(plan.size)
                .memory_type_index(kind);
            let block = Arc::new(Block {
                device: device.clone(),
                memory: unsafe { raw.allocate_memory(&info, None)? },
            });
            for (i, start) in plan.places {
                images[i].block = Some(block.clone());
                unsafe { raw.bind_image_memory(images[i].raw, block.memory, start)? };
                images[i].add_views(&descs[i])?;
            }
        }
        Ok(images)
    }

    /// Without views, too.
    fn without_memory(device: &Arc<Device>, desc: &ImageDesc) -> Result<Self> {
        let raw = &device.raw;
        // Made first, so that `Drop` cleans up if a later step fails. It accepts null handles.
        let mut image = Self {
            device: device.clone(),
            raw: vk::Image::null(),
            memory: vk::DeviceMemory::null(),
            block: None,
            view: vk::ImageView::null(),
            parts: Vec::new(),
            format: desc.format,
            extent: desc.extent,
            depth: desc.depth,
            range: vk::ImageSubresourceRange {
                aspect_mask: match desc.format {
                    vk::Format::D32_SFLOAT => vk::ImageAspectFlags::DEPTH,
                    _ => vk::ImageAspectFlags::COLOR,
                },
                base_mip_level: 0,
                level_count: desc.levels,
                base_array_layer: 0,
                layer_count: desc.layers,
            },
        };

        let mut info = vk::ImageCreateInfo::default()
            .image_type(if desc.depth > 1 {
                vk::ImageType::TYPE_3D
            } else {
                vk::ImageType::TYPE_2D
            })
            .format(desc.format)
            .extent(vk::Extent3D {
                width: desc.extent.width,
                height: desc.extent.height,
                depth: desc.depth,
            })
            .mip_levels(desc.levels)
            .array_layers(desc.layers)
            .samples(vk::SampleCountFlags::from_raw(desc.samples))
            .usage(desc.usage);
        if desc.cube {
            info = info.flags(vk::ImageCreateFlags::CUBE_COMPATIBLE);
        }
        let mut formats = vk::ImageFormatListCreateInfo::default().view_formats(desc.view_formats);
        if desc.view_formats.len() > 1 {
            info = info
                .flags(info.flags | vk::ImageCreateFlags::MUTABLE_FORMAT)
                .push_next(&mut formats);
        }
        let mut external = vk::ExternalMemoryImageCreateInfo::default();
        if let Memory::ImportWin32 { kind, .. } | Memory::ExportWin32 { kind } = desc.memory {
            external.handle_types = kind;
            info = info.push_next(&mut external);
        }

        image.raw = unsafe { raw.create_image(&info, None)? };
        Ok(image)
    }

    /// The image must have its memory.
    fn add_views(&mut self, desc: &ImageDesc) -> Result<()> {
        let raw = &self.device.raw;
        unsafe {
            let mut info = vk::ImageViewCreateInfo::default()
                .image(self.raw)
                .view_type(match desc.layers {
                    _ if desc.depth > 1 => vk::ImageViewType::TYPE_3D,
                    _ if desc.cube => vk::ImageViewType::CUBE,
                    1 => vk::ImageViewType::TYPE_2D,
                    _ => vk::ImageViewType::TYPE_2D_ARRAY,
                })
                .format(desc.format)
                .subresource_range(self.range);
            self.view = raw.create_image_view(&info, None)?;
            if desc.levels * desc.layers > 1 && desc.usage.intersects(PART_USAGES) {
                info = info.view_type(vk::ImageViewType::TYPE_2D);
                for layer in 0..desc.layers {
                    for level in 0..desc.levels {
                        info.subresource_range = vk::ImageSubresourceRange {
                            base_mip_level: level,
                            level_count: 1,
                            base_array_layer: layer,
                            layer_count: 1,
                            ..self.range
                        };
                        self.parts.push(raw.create_image_view(&info, None)?);
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn is_depth(&self) -> bool {
        self.range.aspect_mask == vk::ImageAspectFlags::DEPTH
    }

    /// All levels and layers.
    pub(crate) fn range(&self) -> vk::ImageSubresourceRange {
        self.range
    }

    /// Reads an image back as tightly packed 4-byte pixels. It must be in the `GENERAL` layout.
    /// Waits for the GPU, so this is for tests and tools.
    pub fn read(&self) -> Result<Vec<u8>> {
        let size = u64::from(self.extent.width) * u64::from(self.extent.height) * 4;
        let buffer = Buffer::host(&self.device, size, vk::BufferUsageFlags::TRANSFER_DST)?;
        let mut commands = Commands::new(&self.device)?;
        commands.submit(|commands| {
            unsafe { self.copy_to_buffer(commands, buffer.raw) };
            Ok(())
        })?;
        commands.wait()?;
        buffer.read()
    }

    /// Prepares for a render pass that replaces the content, whoever used the image before.
    pub fn begin_rendering(&self, commands: vk::CommandBuffer) {
        let barrier = vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .dst_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
            .dst_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
            // The old content is not needed, so no transfer from another API either.
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
        self.barrier(commands, barrier);
    }

    /// Ends in the `GENERAL` layout and, if `shared`, releases the image to another API.
    pub fn end_rendering(&self, commands: vk::CommandBuffer, shared: bool) {
        let family = self.device.queue_family;
        let barrier = vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
            .src_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .dst_access_mask(vk::AccessFlags2::MEMORY_READ)
            .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .new_layout(vk::ImageLayout::GENERAL)
            .src_queue_family_index(family)
            .dst_queue_family_index(if shared {
                vk::QUEUE_FAMILY_EXTERNAL
            } else {
                family
            });
        self.barrier(commands, barrier);
    }

    /// Records a barrier for all of the image. The caller fills in the rest.
    pub(crate) fn barrier(&self, commands: vk::CommandBuffer, barrier: vk::ImageMemoryBarrier2) {
        let barriers = [barrier.image(self.raw).subresource_range(self.range)];
        let info = vk::DependencyInfo::default().image_memory_barriers(&barriers);
        unsafe { self.device.raw.cmd_pipeline_barrier2(commands, &info) };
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
            for view in &self.parts {
                raw.destroy_image_view(*view, None);
            }
            raw.destroy_image_view(self.view, None);
            raw.destroy_image(self.raw, None);
            raw.free_memory(self.memory, None);
        }
    }
}
