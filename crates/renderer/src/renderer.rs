//! Draws models with sun and ambient light and shadows.

use std::sync::Arc;

use ash::vk;
use glam::camera::rh;
use glam::{Mat4, Vec3};

use crate::buffer::bytes;
use crate::culling::VISIBLE;
use crate::culling::{CONSTANT_STAGES, Constants, Culling, FIRST, SECOND, SHADOWS, Statistics};
use crate::device::Owned;
use crate::frame::{FrameData, Instance, MAX_CASCADES, Objects, View};
use crate::passes::{Passes, Timer, Use};
use crate::pipeline::{Depth, PipelineDesc, compute_pipeline, pipeline, pipeline_layout};
use crate::scene::{Camera, Light, Vertex};
use crate::storage::{Storage, descriptor_sets, set_layout};
use crate::{Device, Image, ImageDesc, Result};

const COLOR_FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;
const NORMAL_FORMAT: vk::Format = vk::Format::A2B10G10R10_UNORM_PACK32;
const DEPTH_FORMAT: vk::Format = vk::Format::D32_SFLOAT;
const PYRAMID_FORMAT: vk::Format = vk::Format::R32_SFLOAT;
/// Enough for pictures of 32768 pixels.
const MAX_PYRAMID_LEVELS: usize = 15;

/// Trades quality for speed.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// Samples per pixel: 1 or 4.
    pub samples: u32,
    /// Width and height of the shadow map of each cascade.
    pub shadow_size: u32,
    /// How many pixels a simpler version of a mesh may be off.
    pub lod_error: f32,
    /// Leave out what is hidden behind other things. Only tests turn this off.
    pub occlusion_culling: bool,
    pub output: Output,
}

/// What ends up in the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Scene,
    /// The world's normals from the depth pre-pass, from 0 to 1. To look for errors.
    Normals,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            samples: 1,
            shadow_size: 4096,
            lod_error: 0.5,
            occlusion_culling: true,
            output: Output::Scene,
        }
    }
}

/// Draws into images of one format, and of one size at a time. Submissions that use the same renderer must go to
/// the same queue in the order in which they were recorded; they may overlap.
pub struct SceneRenderer {
    pub(crate) device: Arc<Device>,
    /// Shared with the models.
    pub(crate) storage: Arc<Storage>,
    settings: Settings,
    culling: Culling,
    layout: Owned<vk::PipelineLayout>,
    pipelines: Pipelines,
    shadow: Image,
    shadow_sampler: Owned<vk::Sampler>,
    target_layout: Owned<vk::DescriptorSetLayout>,
    level_layout: Owned<vk::DescriptorSetLayout>,
    targets: Targets,
    /// The camera's matrix of the last frame, whose depth is in the pyramid.
    pyramid_matrix: Option<Mat4>,
    timer: Timer,
}

struct Pipelines {
    depth: [Owned<vk::Pipeline>; 2],
    shadow: [Owned<vk::Pipeline>; 2],
    /// Opaque, alpha test, blend.
    scene: [Owned<vk::Pipeline>; 3],
    pyramid: Owned<vk::Pipeline>,
    pyramid_from_depth: Owned<vk::Pipeline>,
    output: Owned<vk::Pipeline>,
}

/// Images of the size of the picture, and the descriptor sets for them.
struct Targets {
    extent: vk::Extent2D,
    color: Multisampled,
    normals: Multisampled,
    depth: Image,
    pyramid: Image,
    _pool: Owned<vk::DescriptorPool>,
    /// What the shaders read, see `target_layout`.
    set: vk::DescriptorSet,
    /// For each level of the pyramid: what it is made from, and the level.
    levels: Vec<vk::DescriptorSet>,
}

/// A colour target, and its average over the samples if there are several.
struct Multisampled {
    image: Image,
    resolved: Option<Image>,
}

impl Multisampled {
    fn new(
        device: &Arc<Device>,
        format: vk::Format,
        extent: vk::Extent2D,
        samples: u32,
    ) -> Result<Self> {
        let new = |samples, usage| {
            let desc = ImageDesc {
                format,
                extent,
                samples,
                usage: vk::ImageUsageFlags::COLOR_ATTACHMENT | usage,
                ..Default::default()
            };
            Image::new(device, &desc)
        };
        let single = new(1, vk::ImageUsageFlags::SAMPLED)?;
        Ok(if samples > 1 {
            Self {
                image: new(samples, vk::ImageUsageFlags::empty())?,
                resolved: Some(single),
            }
        } else {
            Self {
                image: single,
                resolved: None,
            }
        })
    }

    /// With one sample per pixel.
    fn single(&self) -> &Image {
        self.resolved.as_ref().unwrap_or(&self.image)
    }

    fn uses(&self) -> [Use<'_>; 2] {
        [Use::Color(&self.image), Use::Color(self.single())]
    }

    fn attachment(&self, clear: Option<Vec3>, resolve: bool) -> vk::RenderingAttachmentInfo<'_> {
        let info = vk::RenderingAttachmentInfo::default()
            .image_view(self.image.view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .store_op(vk::AttachmentStoreOp::STORE);
        let info = match clear {
            Some(clear) => info
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .clear_value(vk::ClearValue {
                    color: vk::ClearColorValue {
                        float32: clear.extend(1.0).to_array(),
                    },
                }),
            None => info.load_op(vk::AttachmentLoadOp::LOAD),
        };
        match &self.resolved {
            Some(resolved) if resolve => info
                .resolve_mode(vk::ResolveModeFlags::AVERAGE)
                .resolve_image_view(resolved.view)
                .resolve_image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL),
            _ => info,
        }
    }
}

/// For drawing depth. Without a clear value, the content stays.
fn depth_target(view: vk::ImageView, clear: Option<f32>) -> vk::RenderingAttachmentInfo<'static> {
    let load = if clear.is_some() {
        vk::AttachmentLoadOp::CLEAR
    } else {
        vk::AttachmentLoadOp::LOAD
    };
    vk::RenderingAttachmentInfo::default()
        .image_view(view)
        .image_layout(vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL)
        .load_op(load)
        .store_op(vk::AttachmentStoreOp::STORE)
        .clear_value(vk::ClearValue {
            depth_stencil: vk::ClearDepthStencilValue {
                depth: clear.unwrap_or_default(),
                stencil: 0,
            },
        })
}

impl SceneRenderer {
    pub fn new(device: &Arc<Device>, format: vk::Format, extent: vk::Extent2D) -> Result<Self> {
        Self::with_settings(device, format, extent, Settings::default())
    }

    pub fn with_settings(
        device: &Arc<Device>,
        format: vk::Format,
        extent: vk::Extent2D,
        settings: Settings,
    ) -> Result<Self> {
        if !matches!(settings.samples, 1 | 4) {
            return Err(format!("{} samples per pixel, not 1 or 4", settings.samples).into());
        }
        let storage = Storage::new(device)?;
        // Outside the map everything is in the sun.
        let info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_BORDER)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_BORDER)
            .border_color(vk::BorderColor::FLOAT_OPAQUE_WHITE)
            .compare_enable(true)
            .compare_op(vk::CompareOp::LESS_OR_EQUAL);
        let sampler = unsafe { device.raw.create_sampler(&info, None)? };
        let shadow_sampler = Owned::new(device, sampler, |device, sampler| unsafe {
            device.destroy_sampler(sampler, None);
        });
        let desc = ImageDesc {
            format: DEPTH_FORMAT,
            extent: vk::Extent2D {
                width: settings.shadow_size,
                height: settings.shadow_size,
            },
            layers: MAX_CASCADES as u32,
            usage: vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
            ..Default::default()
        };
        let shadow = Image::new(device, &desc)?;

        let binding = |(binding, kind, stages): (_, _, vk::ShaderStageFlags)| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(binding)
                .descriptor_type(kind)
                .descriptor_count(1)
                .stage_flags(stages)
        };
        let (fragment, compute) = (
            vk::ShaderStageFlags::FRAGMENT,
            vk::ShaderStageFlags::COMPUTE,
        );
        let texture = vk::DescriptorType::SAMPLED_IMAGE;
        let bindings = [
            (0, vk::DescriptorType::COMBINED_IMAGE_SAMPLER, fragment),
            (1, texture, compute),
            (2, texture, fragment),
            (3, texture, fragment),
        ]
        .map(binding);
        let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        let target_layout = set_layout(device, &info)?;
        let bindings = [
            (0, texture, compute),
            (1, vk::DescriptorType::STORAGE_IMAGE, compute),
        ]
        .map(binding);
        let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        let level_layout = set_layout(device, &info)?;
        let constants = [vk::PushConstantRange {
            stage_flags: CONSTANT_STAGES,
            offset: 0,
            size: size_of::<Constants>() as u32,
        }];
        let sets = [*storage.layout, *target_layout, *level_layout];
        let layout = pipeline_layout(device, &sets, &constants)?;

        let targets = Targets::new(
            device,
            extent,
            settings.samples,
            [*target_layout, *level_layout],
            (&shadow, *shadow_sampler),
        )?;
        Ok(Self {
            device: device.clone(),
            culling: Culling::new(device, *layout)?,
            pipelines: Pipelines::new(device, *layout, format, &settings)?,
            timer: Timer::new(device)?,
            storage,
            settings,
            layout,
            shadow,
            shadow_sampler,
            target_layout,
            level_layout,
            targets,
            pyramid_matrix: None,
        })
    }

    /// For images of another size from now on. Waits until the GPU is idle.
    pub fn resize(&mut self, extent: vk::Extent2D) -> Result<()> {
        if self.targets.extent != extent {
            self.device.wait_idle()?;
            self.targets = Targets::new(
                &self.device,
                extent,
                self.settings.samples,
                [*self.target_layout, *self.level_layout],
                (&self.shadow, *self.shadow_sampler),
            )?;
            self.pyramid_matrix = None;
        }
        Ok(())
    }

    /// Milliseconds on the GPU for each pass of the last frame, which must be done.
    pub fn times(&self) -> Result<Vec<(&'static str, f64)>> {
        self.timer.read()
    }

    /// What the last frame drew. It must be done.
    pub fn statistics(&self) -> Result<Statistics> {
        self.culling.statistics(1)
    }

    /// Replaces the whole image, which must have the renderer's format and size. It ends in the
    /// `GENERAL` layout and, if `shared`, is released to the other API. The models must live
    /// until the commands are done. No model may be added between recording and submitting.
    pub fn record(
        &mut self,
        commands: vk::CommandBuffer,
        image: &Image,
        camera: &Camera,
        light: &Light,
        instances: &[Instance],
        shared: bool,
    ) -> Result<()> {
        if image.extent != self.targets.extent {
            return Err("the image does not have the renderer's size".into());
        }
        let objects = Objects::collect(instances, camera.eye);
        self.culling.prepare(&objects)?;
        let frame = self.frame_data(camera, light, &objects);
        let cascades = frame.cascades;
        let device = self.device.clone();
        let raw = &device.raw;

        self.timer.advance();
        let mut frame_passes = Passes::new(&device, commands, &self.timer);
        let passes = &mut frame_passes;
        let (culling, layout, targets) = (&self.culling, *self.layout, &self.targets);
        self.bind(commands);
        culling.upload(passes, &frame, &objects);

        let pyramid = Use::Compute(&targets.pyramid);
        if self.pyramid_matrix.is_some() {
            passes.keep(pyramid);
        }
        culling.first(passes, layout, pyramid, cascades);

        let shadow = &self.shadow;
        passes.run("shadows", &[Use::DrawBuffers, Use::Depth(shadow)], || {
            for (i, view) in shadow.parts.iter().enumerate().take(cascades as usize) {
                self.begin(
                    commands,
                    None,
                    depth_target(*view, Some(1.0)),
                    shadow.extent,
                );
                self.draw(
                    commands,
                    1 + i as u32,
                    SHADOWS + i as u32,
                    &self.pipelines.shadow,
                );
                unsafe { raw.cmd_end_rendering(commands) };
            }
        });

        let [normals, resolved] = targets.normals.uses();
        let uses = [
            Use::DrawBuffers,
            Use::Depth(&targets.depth),
            normals,
            resolved,
        ];
        let depth_pass = |selection, clear: bool| {
            let normals = targets
                .normals
                .attachment(clear.then_some(Vec3::ZERO), !clear);
            let depth = depth_target(targets.depth.view, clear.then_some(0.0));
            self.begin(commands, Some(normals), depth, targets.extent);
            self.draw(commands, 0, selection, &self.pipelines.depth);
            unsafe { raw.cmd_end_rendering(commands) };
        };
        passes.run("depth", &uses, || depth_pass(FIRST, true));
        self.pyramid(passes);
        // The pyramid's shaders use other push constants.
        culling.second(passes, layout, pyramid);
        passes.run("depth", &uses, || depth_pass(SECOND, false));

        let [color, resolved] = targets.color.uses();
        let uses = [
            Use::DrawBuffers,
            Use::Fragment(shadow),
            Use::DepthTest(&targets.depth),
            color,
            resolved,
        ];
        passes.run("scene", &uses, || {
            let color = targets.color.attachment(Some(light.background), true);
            let depth = depth_target(targets.depth.view, None)
                .image_layout(vk::ImageLayout::DEPTH_READ_ONLY_OPTIMAL)
                .store_op(vk::AttachmentStoreOp::NONE);
            self.begin(commands, Some(color), depth, targets.extent);
            self.draw(commands, 0, VISIBLE, &self.pipelines.scene);
            unsafe { raw.cmd_end_rendering(commands) };
        });

        let uses = [
            Use::Fragment(targets.color.single()),
            Use::Fragment(targets.normals.single()),
        ];
        passes.run("output", &uses, || {
            self.output(commands, image);
            image.end_rendering(commands, shared);
        });
        culling.read_back(passes);
        let names = frame_passes.names();
        self.timer.finish(names);
        if self.settings.occlusion_culling {
            self.pyramid_matrix = Some(frame.views[0].matrix);
        }
        Ok(())
    }

    fn frame_data(&self, camera: &Camera, light: &Light, objects: &Objects) -> FrameData {
        let extent = self.targets.extent;
        let aspect = extent.width as f32 / extent.height as f32;
        let projection =
            rh::proj::vulkan::perspective_infinite_reverse(camera.fov, aspect, camera.near);
        let forward = camera.forward.normalize_or(Vec3::Z);
        let mut views = [View::default(); 1 + MAX_CASCADES];
        views[0] = View {
            matrix: projection * rh::view::look_to_mat4(camera.eye, forward, camera.up),
            scale: extent.height as f32 / (2.0 * (camera.fov / 2.0).tan()),
            perspective: 1,
            ..Default::default()
        };
        let sun = light.sun_direction.normalize_or(Vec3::Y);
        let texel = 2.0 * light.shadow_radius / self.settings.shadow_size as f32;
        views[1] = View {
            matrix: shadow_projection(light, sun, self.settings.shadow_size),
            scale: 1.0 / texel,
            texel,
            ..Default::default()
        };
        let mut buffers = self.culling.addresses();
        let arrays = self.storage.arrays();
        buffers.meshes = arrays.meshes.buffer.address;
        buffers.materials = arrays.materials.buffer.address;
        FrameData {
            views,
            pyramid_matrix: self.pyramid_matrix.unwrap_or_default(),
            eye: camera.eye.extend(1.0),
            sun_direction: sun.extend(0.0),
            sun: light.sun.extend(0.0),
            sky: light.sky.extend(0.0),
            ground: light.ground.extend(0.0),
            buffers,
            first_block: objects.first_block,
            size: [extent.width, extent.height],
            has_pyramid: self.pyramid_matrix.is_some().into(),
            cascades: 1,
            lod_error: self.settings.lod_error,
            unused: [0; 3],
        }
    }

    /// Binds what stays the same for the whole frame.
    fn bind(&self, commands: vk::CommandBuffer) {
        let raw = &self.device.raw;
        let sets = [self.storage.set, self.targets.set];
        let arrays = self.storage.arrays();
        unsafe {
            for point in [
                vk::PipelineBindPoint::GRAPHICS,
                vk::PipelineBindPoint::COMPUTE,
            ] {
                raw.cmd_bind_descriptor_sets(commands, point, *self.layout, 0, &sets, &[]);
            }
            raw.cmd_bind_vertex_buffers(commands, 0, &[arrays.vertices.buffer.raw], &[0]);
            let indices = arrays.indices.buffer.raw;
            raw.cmd_bind_index_buffer(commands, indices, 0, vk::IndexType::UINT32);
        }
    }

    /// Starts a pass over whole images.
    fn begin(
        &self,
        commands: vk::CommandBuffer,
        color: Option<vk::RenderingAttachmentInfo>,
        depth: vk::RenderingAttachmentInfo,
        extent: vk::Extent2D,
    ) {
        let raw = &self.device.raw;
        let area = vk::Rect2D {
            extent,
            ..Default::default()
        };
        let info = vk::RenderingInfo::default()
            .render_area(area)
            .layer_count(1)
            .color_attachments(color.as_slice())
            .depth_attachment(&depth);
        let viewport = vk::Viewport {
            width: extent.width as f32,
            height: extent.height as f32,
            max_depth: 1.0,
            ..Default::default()
        };
        unsafe {
            raw.cmd_begin_rendering(commands, &info);
            raw.cmd_set_viewport(commands, 0, &[viewport]);
            raw.cmd_set_scissor(commands, 0, &[area]);
        }
    }

    /// Draws a selection with one pipeline for each kind of surface.
    fn draw(
        &self,
        commands: vk::CommandBuffer,
        view: u32,
        selection: u32,
        pipelines: &[Owned<vk::Pipeline>],
    ) {
        let raw = &self.device.raw;
        let constants = [self.culling.constants(view)];
        for (surface, pipeline) in pipelines.iter().enumerate() {
            let point = vk::PipelineBindPoint::GRAPHICS;
            unsafe {
                raw.cmd_bind_pipeline(commands, point, **pipeline);
                // Once would be enough, but lavapipe loses them for the fragment shader if the
                // pipeline before has none.
                let (layout, stages) = (*self.layout, CONSTANT_STAGES);
                raw.cmd_push_constants(commands, layout, stages, 0, bytes(&constants));
            }
            self.culling.draw(commands, selection, surface);
        }
    }

    /// Makes the pyramid from the depth image.
    fn pyramid(&self, passes: &mut Passes) {
        let (raw, commands) = (&self.device.raw, passes.commands);
        let targets = &self.targets;
        let point = vk::PipelineBindPoint::COMPUTE;
        let mut source = targets.extent;
        let mut size = targets.pyramid.extent;
        for (i, set) in targets.levels.iter().enumerate() {
            let pipeline = if i == 0 {
                *self.pipelines.pyramid_from_depth
            } else {
                *self.pipelines.pyramid
            };
            let uses = [Use::Compute(&targets.depth), Use::Storage(&targets.pyramid)];
            passes.run("pyramid", &uses, || unsafe {
                raw.cmd_bind_pipeline(commands, point, pipeline);
                raw.cmd_bind_descriptor_sets(commands, point, *self.layout, 2, &[*set], &[]);
                let constants = [source.width, source.height];
                let stages = CONSTANT_STAGES;
                raw.cmd_push_constants(commands, *self.layout, stages, 0, bytes(&constants));
                raw.cmd_dispatch(commands, size.width.div_ceil(8), size.height.div_ceil(8), 1);
            });
            source = size;
            size.width = (size.width / 2).max(1);
            size.height = (size.height / 2).max(1);
        }
    }

    /// Copies to the target image.
    fn output(&self, commands: vk::CommandBuffer, image: &Image) {
        let raw = &self.device.raw;
        image.begin_rendering(commands);
        // The pipeline does not write alpha, so it stays at 1.
        let colors = [vk::RenderingAttachmentInfo::default()
            .image_view(image.view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::STORE)
            .clear_value(vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.0, 0.0, 0.0, 1.0],
                },
            })];
        let area = vk::Rect2D {
            extent: image.extent,
            ..Default::default()
        };
        let info = vk::RenderingInfo::default()
            .render_area(area)
            .layer_count(1)
            .color_attachments(&colors);
        let point = vk::PipelineBindPoint::GRAPHICS;
        unsafe {
            raw.cmd_begin_rendering(commands, &info);
            // Viewport and scissor are still those of the scene, which has the same size.
            raw.cmd_bind_pipeline(commands, point, *self.pipelines.output);
            raw.cmd_draw(commands, 3, 1, 0, 0);
            raw.cmd_end_rendering(commands);
        }
    }
}

impl Targets {
    fn new(
        device: &Arc<Device>,
        extent: vk::Extent2D,
        samples: u32,
        [target_layout, level_layout]: [vk::DescriptorSetLayout; 2],
        (shadow, shadow_sampler): (&Image, vk::Sampler),
    ) -> Result<Self> {
        let color = Multisampled::new(device, COLOR_FORMAT, extent, samples)?;
        let normals = Multisampled::new(device, NORMAL_FORMAT, extent, samples)?;
        let desc = ImageDesc {
            format: DEPTH_FORMAT,
            extent,
            samples,
            usage: vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
            ..Default::default()
        };
        let depth = Image::new(device, &desc)?;
        // Powers of two, so that a texel always covers exactly 2x2 texels of the level below.
        let half = |size: u32| size.div_ceil(2).next_power_of_two();
        let size = vk::Extent2D {
            width: half(extent.width),
            height: half(extent.height),
        };
        let desc = ImageDesc {
            format: PYRAMID_FORMAT,
            extent: size,
            levels: size.width.max(size.height).ilog2() + 1,
            usage: vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED,
            ..Default::default()
        };
        let pyramid = Image::new(device, &desc)?;
        let level_views = if pyramid.parts.is_empty() {
            std::slice::from_ref(&pyramid.view)
        } else {
            &pyramid.parts
        };

        let pool_size = |ty, descriptor_count| vk::DescriptorPoolSize {
            ty,
            descriptor_count,
        };
        let count = MAX_PYRAMID_LEVELS as u32;
        let sizes = [
            pool_size(vk::DescriptorType::COMBINED_IMAGE_SAMPLER, 1),
            pool_size(vk::DescriptorType::SAMPLED_IMAGE, 3 + count),
            pool_size(vk::DescriptorType::STORAGE_IMAGE, count),
        ];
        let info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(1 + count)
            .pool_sizes(&sizes);
        let mut layouts = vec![level_layout; 1 + level_views.len()];
        layouts[0] = target_layout;
        let (pool, sets) = descriptor_sets(device, &info, &layouts)?;
        let (set, levels) = (sets[0], sets[1..].to_vec());

        let write = |set, binding, kind, view, layout| {
            let images = [vk::DescriptorImageInfo::default()
                .sampler(shadow_sampler)
                .image_view(view)
                .image_layout(layout)];
            let write = vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(binding)
                .descriptor_type(kind)
                .image_info(&images);
            unsafe { device.raw.update_descriptor_sets(&[write], &[]) };
        };
        let read = vk::ImageLayout::READ_ONLY_OPTIMAL;
        let read_depth = vk::ImageLayout::DEPTH_READ_ONLY_OPTIMAL;
        let general = vk::ImageLayout::GENERAL;
        let combined = vk::DescriptorType::COMBINED_IMAGE_SAMPLER;
        let texture = vk::DescriptorType::SAMPLED_IMAGE;
        write(set, 0, combined, shadow.view, read_depth);
        write(set, 1, texture, pyramid.view, read);
        write(set, 2, texture, color.single().view, read);
        write(set, 3, texture, normals.single().view, read);
        for (i, set) in levels.iter().enumerate() {
            let (view, layout) = match i {
                0 => (depth.view, read_depth),
                _ => (level_views[i - 1], general),
            };
            write(*set, 0, texture, view, layout);
            let storage = vk::DescriptorType::STORAGE_IMAGE;
            write(*set, 1, storage, level_views[i], general);
        }
        Ok(Self {
            extent,
            color,
            normals,
            depth,
            pyramid,
            _pool: pool,
            set,
            levels,
        })
    }
}

impl Pipelines {
    fn new(
        device: &Arc<Device>,
        layout: vk::PipelineLayout,
        format: vk::Format,
        settings: &Settings,
    ) -> Result<Self> {
        macro_rules! spirv {
            ($name:literal) => {
                include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".spv"))
            };
        }
        let bindings = [vk::VertexInputBindingDescription {
            binding: 0,
            stride: size_of::<Vertex>() as u32,
            input_rate: vk::VertexInputRate::VERTEX,
        }];
        let attribute = |location, format, offset: usize| vk::VertexInputAttributeDescription {
            location,
            binding: 0,
            format,
            offset: offset as u32,
        };
        let (vec2, vec3) = (vk::Format::R32G32_SFLOAT, vk::Format::R32G32B32_SFLOAT);
        let attributes = [
            attribute(0, vec3, std::mem::offset_of!(Vertex, position)),
            attribute(1, vec3, std::mem::offset_of!(Vertex, normal)),
            attribute(2, vec2, std::mem::offset_of!(Vertex, uv)),
            attribute(3, vec3, std::mem::offset_of!(Vertex, tangent)),
        ];
        let multisampled = settings.samples > 1;

        // Reversed: 1 is near, 0 is infinitely far.
        let depth_state = Depth {
            format: DEPTH_FORMAT,
            compare: vk::CompareOp::GREATER,
            write: true,
            bias: (0.0, 0.0),
        };
        let depth = PipelineDesc {
            layout,
            vertex: spirv!("scene.vert"),
            fragment: Some(spirv!("depth.frag")),
            bindings: &bindings,
            attributes: &attributes,
            cull_back: true,
            color: Some(NORMAL_FORMAT),
            depth: Some(depth_state),
            samples: settings.samples,
            ..Default::default()
        };
        let depth_alpha_test = PipelineDesc {
            constants: [true, multisampled, false],
            alpha_to_coverage: multisampled,
            ..depth
        };

        let test = |compare| {
            Some(Depth {
                compare,
                write: false,
                ..depth_state
            })
        };
        let opaque = PipelineDesc {
            fragment: Some(spirv!("scene.frag")),
            constants: [false, multisampled, true],
            color: Some(COLOR_FORMAT),
            depth: test(vk::CompareOp::GREATER_OR_EQUAL),
            ..depth
        };
        let alpha_test = PipelineDesc {
            constants: [true, multisampled, false],
            // Where the pre-pass left a hole, the depth is that of something else.
            depth: test(vk::CompareOp::EQUAL),
            ..opaque
        };
        let blend = PipelineDesc {
            constants: [false, multisampled, false],
            alpha_blend: true,
            ..opaque
        };

        let shadow = PipelineDesc {
            fragment: None,
            // Thin parts are not closed, so both sides count.
            cull_back: false,
            color: None,
            depth: Some(Depth {
                format: DEPTH_FORMAT,
                compare: vk::CompareOp::LESS,
                write: true,
                bias: (1.0, 1.5),
            }),
            samples: 1,
            ..depth
        };
        let shadow_alpha_test = PipelineDesc {
            fragment: Some(spirv!("shadow.frag")),
            ..shadow
        };

        let output = PipelineDesc {
            layout,
            vertex: spirv!("output.vert"),
            fragment: Some(spirv!("output.frag")),
            constants: [settings.output == Output::Normals, false, false],
            color: Some(format),
            ..Default::default()
        };
        let from_depth: &[u8] = if multisampled {
            spirv!("pyramid_ms.comp")
        } else {
            spirv!("pyramid.comp")
        };
        let pipeline = |desc| pipeline(device, desc);
        let compute = |code| compute_pipeline(device, layout, code, [false; 3]);
        Ok(Self {
            depth: [pipeline(&depth)?, pipeline(&depth_alpha_test)?],
            shadow: [pipeline(&shadow)?, pipeline(&shadow_alpha_test)?],
            scene: [
                pipeline(&opaque)?,
                pipeline(&alpha_test)?,
                pipeline(&blend)?,
            ],
            pyramid: compute(spirv!("pyramid.comp"))?,
            pyramid_from_depth: compute(from_depth)?,
            output: pipeline(&output)?,
        })
    }
}

/// How far from the shadow box towards the sun things still cast shadows into it, in metres.
const SHADOW_REACH: f32 = 300.0;

/// World to the shadow map's clip space.
fn shadow_projection(light: &Light, sun: Vec3, size: u32) -> Mat4 {
    let radius = light.shadow_radius;
    let up = if sun.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    let to_light = rh::view::look_to_mat4(Vec3::ZERO, -sun, up);
    // Moves in steps of whole texels, so that edges do not flicker when the centre moves.
    let texel = 2.0 * radius / size as f32;
    let center = to_light.transform_point3(light.shadow_center);
    let (x, y) = (
        (center.x / texel).round() * texel,
        (center.y / texel).round() * texel,
    );
    // The view looks along -z.
    let (near, far) = (-center.z - SHADOW_REACH, -center.z + 2.0 * radius);
    let (left, right) = (x - radius, x + radius);
    let (bottom, top) = (y - radius, y + radius);
    rh::proj::vulkan::orthographic(left, right, bottom, top, near, far) * to_light
}
