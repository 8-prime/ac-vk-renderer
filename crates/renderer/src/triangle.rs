//! An animated test picture: a turning triangle on a background that encodes the frame number.

use std::f32::consts::TAU;
use std::io::Cursor;
use std::sync::Arc;

use ash::vk;

use crate::image::COLOR_RANGE;
use crate::{Device, Image, Result};

pub struct Triangle {
    device: Arc<Device>,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
}

impl Triangle {
    /// Frames for one full turn.
    pub const PERIOD: u32 = 120;

    /// The background has the frame number in red (low byte) and green (high byte). Every pixel
    /// carries it, so a torn or stale frame shows. Blue tells it apart from an empty image.
    pub fn background(frame: u32) -> [u8; 3] {
        [frame as u8, (frame >> 8) as u8, 64]
    }

    pub fn new(device: &Arc<Device>, format: vk::Format) -> Result<Self> {
        let raw = &device.raw;
        // Made first, so that `Drop` cleans up if a later step fails. It accepts null handles.
        let mut triangle = Self {
            device: device.clone(),
            layout: vk::PipelineLayout::null(),
            pipeline: vk::Pipeline::null(),
        };
        let constants = [vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::VERTEX,
            offset: 0,
            size: 8,
        }];
        let info = vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&constants);
        triangle.layout = unsafe { raw.create_pipeline_layout(&info, None)? };

        let vertex = include_bytes!(concat!(env!("OUT_DIR"), "/triangle.vert.spv"));
        let fragment = include_bytes!(concat!(env!("OUT_DIR"), "/triangle.frag.spv"));
        let vertex = shader(device, vertex)?;
        let fragment = shader(device, fragment).inspect_err(|_| unsafe {
            raw.destroy_shader_module(vertex, None);
        })?;
        let pipeline = pipeline(device, triangle.layout, format, vertex, fragment);
        unsafe {
            raw.destroy_shader_module(vertex, None);
            raw.destroy_shader_module(fragment, None);
        }
        triangle.pipeline = pipeline?;
        Ok(triangle)
    }

    /// Replaces the whole image. It ends in the `GENERAL` layout and, if `shared`, is released
    /// to the other API.
    pub fn record(&self, commands: vk::CommandBuffer, image: &Image, frame: u32, shared: bool) {
        let raw = &self.device.raw;
        let family = self.device.queue_family;
        let acquire = vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .dst_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
            .dst_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
            // The old content is not needed, so no transfer from the other API either.
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .image(image.raw)
            .subresource_range(COLOR_RANGE);
        let release = vk::ImageMemoryBarrier2::default()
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
            })
            .image(image.raw)
            .subresource_range(COLOR_RANGE);

        let [r, g, b] = Self::background(frame).map(|c| f32::from(c) / 255.0);
        let attachments = [vk::RenderingAttachmentInfo::default()
            .image_view(image.view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::STORE)
            .clear_value(vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [r, g, b, 1.0],
                },
            })];
        let area = vk::Rect2D {
            extent: image.extent,
            ..Default::default()
        };
        let rendering = vk::RenderingInfo::default()
            .render_area(area)
            .layer_count(1)
            .color_attachments(&attachments);
        let (width, height) = (image.extent.width as f32, image.extent.height as f32);
        let viewport = vk::Viewport {
            width,
            height,
            max_depth: 1.0,
            ..Default::default()
        };
        let angle = (frame % Self::PERIOD) as f32 / Self::PERIOD as f32 * TAU;
        let mut constants = [0; 8];
        constants[..4].copy_from_slice(&angle.to_ne_bytes());
        constants[4..].copy_from_slice(&(width / height).to_ne_bytes());

        unsafe {
            raw.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&[acquire]),
            );
            raw.cmd_begin_rendering(commands, &rendering);
            raw.cmd_bind_pipeline(commands, vk::PipelineBindPoint::GRAPHICS, self.pipeline);
            raw.cmd_set_viewport(commands, 0, &[viewport]);
            raw.cmd_set_scissor(commands, 0, &[area]);
            raw.cmd_push_constants(
                commands,
                self.layout,
                vk::ShaderStageFlags::VERTEX,
                0,
                &constants,
            );
            raw.cmd_draw(commands, 3, 1, 0, 0);
            raw.cmd_end_rendering(commands);
            raw.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&[release]),
            );
        }
    }
}

impl Drop for Triangle {
    fn drop(&mut self) {
        unsafe {
            self.device.raw.destroy_pipeline(self.pipeline, None);
            self.device.raw.destroy_pipeline_layout(self.layout, None);
        }
    }
}

fn shader(device: &Device, spirv: &[u8]) -> Result<vk::ShaderModule> {
    let code = ash::util::read_spv(&mut Cursor::new(spirv))?;
    let info = vk::ShaderModuleCreateInfo::default().code(&code);
    Ok(unsafe { device.raw.create_shader_module(&info, None)? })
}

fn pipeline(
    device: &Device,
    layout: vk::PipelineLayout,
    format: vk::Format,
    vertex: vk::ShaderModule,
    fragment: vk::ShaderModule,
) -> Result<vk::Pipeline> {
    let stage = |stage, module| {
        vk::PipelineShaderStageCreateInfo::default()
            .stage(stage)
            .module(module)
            .name(c"main")
    };
    let stages = [
        stage(vk::ShaderStageFlags::VERTEX, vertex),
        stage(vk::ShaderStageFlags::FRAGMENT, fragment),
    ];
    let vertices = vk::PipelineVertexInputStateCreateInfo::default();
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
    let samples = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let attachments = [vk::PipelineColorBlendAttachmentState::default()
        .color_write_mask(vk::ColorComponentFlags::RGBA)];
    let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachments);
    let dynamic = vk::PipelineDynamicStateCreateInfo::default()
        .dynamic_states(&[vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR]);
    let formats = [format];
    let mut rendering =
        vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertices)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&samples)
        .color_blend_state(&blend)
        .dynamic_state(&dynamic)
        .layout(layout)
        .push_next(&mut rendering);
    let pipelines = unsafe {
        device
            .raw
            .create_graphics_pipelines(vk::PipelineCache::null(), &[info], None)
    };
    Ok(pipelines.map_err(|(_, error)| error)?[0])
}
