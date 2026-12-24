//! An animated test picture: a turning triangle on a background that encodes the frame number.

use std::f32::consts::TAU;
use std::sync::Arc;

use ash::vk;

use crate::pipeline::{PipelineDesc, pipeline};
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

        triangle.pipeline = pipeline(
            device,
            &PipelineDesc {
                layout: triangle.layout,
                vertex: include_bytes!(concat!(env!("OUT_DIR"), "/triangle.vert.spv")),
                fragment: Some(include_bytes!(concat!(
                    env!("OUT_DIR"),
                    "/triangle.frag.spv"
                ))),
                color: Some(format),
                ..Default::default()
            },
        )?;
        Ok(triangle)
    }

    /// Replaces the whole image. It ends in the `GENERAL` layout and, if `shared`, is released
    /// to the other API.
    pub fn record(&self, commands: vk::CommandBuffer, image: &Image, frame: u32, shared: bool) {
        let raw = &self.device.raw;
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

        image.begin_rendering(commands);
        unsafe {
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
        }
        image.end_rendering(commands, shared);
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
