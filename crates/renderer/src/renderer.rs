//! Draws models with sun and ambient light and one shadow map.

use std::sync::Arc;

use ash::vk;
use glam::camera::rh;
use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::buffer::Buffer;
use crate::model::{MATERIAL_TEXTURES, Model, Sphere};
use crate::pipeline::{Depth, PipelineDesc, pipeline};
use crate::scene::{Camera, Light, Material, Mesh, Projection, Surface, Vertex};
use crate::{Device, Image, ImageDesc, Memory, Result};

const DEPTH_FORMAT: vk::Format = vk::Format::D32_SFLOAT;
const SHADOW_SIZE: u32 = 4096;
/// How far from the shadow box towards the sun things still cast shadows into it, in metres.
const SHADOW_REACH: f32 = 300.0;

/// A model in the world.
#[derive(Clone, Copy)]
pub struct Instance<'a> {
    pub model: &'a Model,
    /// From the model to the world.
    pub root: Mat4,
    /// As from [`Model::transforms`].
    pub transforms: &'a [Mat4],
}

/// Draws into images of one format, and of one size at a time. Submissions that use the same renderer must go to
/// the same queue; they may overlap.
pub struct SceneRenderer {
    pub(crate) device: Arc<Device>,
    pub(crate) sampler: vk::Sampler,
    pub(crate) material_layout: vk::DescriptorSetLayout,
    shadow_sampler: vk::Sampler,
    frame_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    opaque: vk::Pipeline,
    alpha_test: vk::Pipeline,
    blend: vk::Pipeline,
    shadow_opaque: vk::Pipeline,
    shadow_alpha_test: vk::Pipeline,
    pool: vk::DescriptorPool,
    frame_set: vk::DescriptorSet,
    resources: Option<Resources>,
}

struct Resources {
    frame: Buffer,
    depth: Image,
    shadow: Image,
}

/// Matches `Frame` in frame.glsl.
#[repr(C)]
struct FrameData {
    view_projection: Mat4,
    shadow: Mat4,
    eye: Vec4,
    sun_direction: Vec4,
    sun: Vec4,
    sky: Vec4,
    ground: Vec4,
    shadow_texel: Vec4,
}

/// Matches `Constants` in frame.glsl.
#[repr(C)]
struct Constants {
    model: Mat4,
    ambient: f32,
    diffuse: f32,
    specular: f32,
    shininess: f32,
    emissive: f32,
    alpha_ref: f32,
    detail_scale: f32,
    flags: u32,
    layer_scales: [Vec2; 4],
}

// Vulkan guarantees no more.
const _: () = assert!(size_of::<Constants>() <= 128);

// Match the constants in frame.glsl.
const NORMAL_MAP: u32 = 1;
const DETAIL_MAP: u32 = 2;
const LAYERS: u32 = 4;
const LAYERS_FROM_TOP: u32 = 8;

const CONSTANT_STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::VERTEX.as_raw() | vk::ShaderStageFlags::FRAGMENT.as_raw(),
);

struct Draw<'a> {
    model: &'a Model,
    mesh: &'a Mesh,
    set: vk::DescriptorSet,
    world: Mat4,
    bounds: Sphere,
}

impl Draw<'_> {
    fn material(&self) -> &Material {
        self.model.material(self.mesh)
    }
}

impl SceneRenderer {
    pub fn new(device: &Arc<Device>, format: vk::Format, extent: vk::Extent2D) -> Result<Self> {
        // Made first, so that `Drop` cleans up if a later step fails. It accepts null handles.
        let mut renderer = Self {
            device: device.clone(),
            sampler: vk::Sampler::null(),
            material_layout: vk::DescriptorSetLayout::null(),
            shadow_sampler: vk::Sampler::null(),
            frame_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            opaque: vk::Pipeline::null(),
            alpha_test: vk::Pipeline::null(),
            blend: vk::Pipeline::null(),
            shadow_opaque: vk::Pipeline::null(),
            shadow_alpha_test: vk::Pipeline::null(),
            pool: vk::DescriptorPool::null(),
            frame_set: vk::DescriptorSet::null(),
            resources: None,
        };
        renderer.create_layouts()?;
        renderer.create_pipelines(format)?;
        renderer.create_resources(extent)?;
        Ok(renderer)
    }

    fn create_layouts(&mut self) -> Result<()> {
        let raw = &self.device.raw;
        let linear = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR);
        let anisotropy = self.device.max_anisotropy.min(8.0);
        let info = linear
            .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
            .max_lod(vk::LOD_CLAMP_NONE)
            .anisotropy_enable(anisotropy >= 1.0)
            .max_anisotropy(anisotropy.max(1.0));
        self.sampler = unsafe { raw.create_sampler(&info, None)? };
        // Outside the map everything is in the sun.
        let info = linear
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_BORDER)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_BORDER)
            .border_color(vk::BorderColor::FLOAT_OPAQUE_WHITE)
            .compare_enable(true)
            .compare_op(vk::CompareOp::LESS_OR_EQUAL);
        self.shadow_sampler = unsafe { raw.create_sampler(&info, None)? };

        let binding = |binding, kind, stages| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(binding)
                .descriptor_type(kind)
                .descriptor_count(1)
                .stage_flags(stages)
        };
        let texture = vk::DescriptorType::COMBINED_IMAGE_SAMPLER;
        let fragment = vk::ShaderStageFlags::FRAGMENT;
        let bindings = [
            binding(0, vk::DescriptorType::UNIFORM_BUFFER, CONSTANT_STAGES),
            binding(1, texture, fragment),
        ];
        let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        self.frame_layout = unsafe { raw.create_descriptor_set_layout(&info, None)? };
        let bindings: [_; MATERIAL_TEXTURES] =
            std::array::from_fn(|i| binding(i as u32, texture, fragment));
        let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        self.material_layout = unsafe { raw.create_descriptor_set_layout(&info, None)? };

        let sets = [self.frame_layout, self.material_layout];
        let constants = [vk::PushConstantRange {
            stage_flags: CONSTANT_STAGES,
            offset: 0,
            size: size_of::<Constants>() as u32,
        }];
        let info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&sets)
            .push_constant_ranges(&constants);
        self.layout = unsafe { raw.create_pipeline_layout(&info, None)? };
        Ok(())
    }

    fn create_pipelines(&mut self, format: vk::Format) -> Result<()> {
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
        let position = attribute(0, vec3, std::mem::offset_of!(Vertex, position));
        let uv = attribute(2, vec2, std::mem::offset_of!(Vertex, uv));
        let attributes = [
            position,
            attribute(1, vec3, std::mem::offset_of!(Vertex, normal)),
            uv,
            attribute(3, vec3, std::mem::offset_of!(Vertex, tangent)),
        ];
        let opaque = PipelineDesc {
            layout: self.layout,
            vertex: include_bytes!(concat!(env!("OUT_DIR"), "/scene.vert.spv")),
            fragment: Some(include_bytes!(concat!(env!("OUT_DIR"), "/scene.frag.spv"))),
            // Alpha test, and gloss in the alpha channel.
            constants: [false, true],
            bindings: &bindings,
            attributes: &attributes,
            cull_back: true,
            color: Some(format),
            // Reversed: 1 is near, 0 is infinitely far.
            depth: Some(Depth {
                format: DEPTH_FORMAT,
                compare: vk::CompareOp::GREATER_OR_EQUAL,
                write: true,
                bias: (0.0, 0.0),
            }),
            ..Default::default()
        };
        self.opaque = pipeline(&self.device, &opaque)?;
        let alpha_test = PipelineDesc {
            constants: [true, false],
            ..opaque
        };
        self.alpha_test = pipeline(&self.device, &alpha_test)?;
        let blend = PipelineDesc {
            constants: [false, false],
            alpha_blend: true,
            depth: opaque.depth.map(|depth| Depth {
                write: false,
                ..depth
            }),
            ..opaque
        };
        self.blend = pipeline(&self.device, &blend)?;

        let attributes = [position, uv];
        let shadow = PipelineDesc {
            vertex: include_bytes!(concat!(env!("OUT_DIR"), "/shadow.vert.spv")),
            fragment: None,
            attributes: &attributes,
            // Thin parts are not closed, so both sides count.
            cull_back: false,
            color: None,
            depth: Some(Depth {
                format: DEPTH_FORMAT,
                compare: vk::CompareOp::LESS,
                write: true,
                bias: (1.0, 1.5),
            }),
            ..opaque
        };
        self.shadow_opaque = pipeline(&self.device, &shadow)?;
        let shadow_alpha_test = PipelineDesc {
            fragment: Some(include_bytes!(concat!(env!("OUT_DIR"), "/shadow.frag.spv"))),
            ..shadow
        };
        self.shadow_alpha_test = pipeline(&self.device, &shadow_alpha_test)?;
        Ok(())
    }

    /// For images of another size from now on. Waits until the GPU is idle.
    pub fn resize(&mut self, extent: vk::Extent2D) -> Result<()> {
        let resources = self.resources.as_mut().expect("made in `new`");
        if resources.depth.extent != extent {
            self.device.wait_idle()?;
            resources.depth = depth_image(&self.device, extent, vk::ImageUsageFlags::empty())?;
        }
        Ok(())
    }

    fn create_resources(&mut self, extent: vk::Extent2D) -> Result<()> {
        let shadow_extent = vk::Extent2D {
            width: SHADOW_SIZE,
            height: SHADOW_SIZE,
        };
        let resources = Resources {
            frame: Buffer::new(
                &self.device,
                size_of::<FrameData>() as u64,
                vk::BufferUsageFlags::UNIFORM_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
            )?,
            depth: depth_image(&self.device, extent, vk::ImageUsageFlags::empty())?,
            shadow: depth_image(&self.device, shadow_extent, vk::ImageUsageFlags::SAMPLED)?,
        };

        let raw = &self.device.raw;
        let sizes = [
            vk::DescriptorType::UNIFORM_BUFFER,
            vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
        ]
        .map(|ty| vk::DescriptorPoolSize {
            ty,
            descriptor_count: 1,
        });
        let info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(1)
            .pool_sizes(&sizes);
        let layouts = [self.frame_layout];
        unsafe {
            self.pool = raw.create_descriptor_pool(&info, None)?;
            let info = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(self.pool)
                .set_layouts(&layouts);
            self.frame_set = raw.allocate_descriptor_sets(&info)?[0];
        }
        let buffers = [vk::DescriptorBufferInfo::default()
            .buffer(resources.frame.raw)
            .range(vk::WHOLE_SIZE)];
        let images = [vk::DescriptorImageInfo::default()
            .sampler(self.shadow_sampler)
            .image_view(resources.shadow.view)
            .image_layout(vk::ImageLayout::DEPTH_READ_ONLY_OPTIMAL)];
        let write = vk::WriteDescriptorSet::default().dst_set(self.frame_set);
        let writes = [
            write
                .dst_binding(0)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                .buffer_info(&buffers),
            write
                .dst_binding(1)
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .image_info(&images),
        ];
        unsafe { raw.update_descriptor_sets(&writes, &[]) };
        self.resources = Some(resources);
        Ok(())
    }

    /// Replaces the whole image, which must have the renderer's format and size. It ends in the
    /// `GENERAL` layout and, if `shared`, is released to the other API. The models must live
    /// until the commands are done.
    pub fn record(
        &self,
        commands: vk::CommandBuffer,
        image: &Image,
        camera: &Camera,
        light: &Light,
        instances: &[Instance],
        shared: bool,
    ) {
        let resources = self.resources.as_ref().expect("made in `new`");
        debug_assert_eq!(image.extent, resources.depth.extent);
        let raw = &self.device.raw;

        let extent = image.extent;
        let aspect = extent.width as f32 / extent.height as f32;
        let projection =
            rh::proj::vulkan::perspective_infinite_reverse(camera.fov, aspect, camera.near);
        let forward = camera.forward.normalize_or(Vec3::Z);
        let view_projection = projection * rh::view::look_to_mat4(camera.eye, forward, camera.up);
        let sun = light.sun_direction.normalize_or(Vec3::Y);
        let shadow_projection = shadow_projection(light, sun);
        // From clip space to texture coordinates.
        let to_texture = Mat4::from_translation(Vec3::new(0.5, 0.5, 0.0))
            * Mat4::from_scale(Vec3::new(0.5, 0.5, 1.0));
        let frame = FrameData {
            view_projection,
            shadow: to_texture * shadow_projection,
            eye: camera.eye.extend(1.0),
            sun_direction: sun.extend(0.0),
            sun: light.sun.extend(0.0),
            sky: light.sky.extend(0.0),
            ground: light.ground.extend(0.0),
            shadow_texel: Vec4::splat(2.0 * light.shadow_radius / SHADOW_SIZE as f32),
        };

        let draws = visible(instances, camera.eye);
        let shadow_planes = planes(&shadow_projection);
        let casters = draws.iter().filter(|draw| {
            draw.mesh.cast_shadows
                && draw.material().surface != Surface::Blend
                && inside(&shadow_planes, &draw.bounds)
        });
        let view_planes = planes(&view_projection);
        let seen: Vec<_> = draws
            .iter()
            .filter(|draw| inside(&view_planes, &draw.bounds))
            .collect();
        let of = |surface| {
            let seen = seen.iter().copied();
            seen.filter(move |draw: &&Draw| draw.material().surface == surface)
        };
        let mut blended: Vec<_> = of(Surface::Blend).collect();
        let distance = |draw: &Draw| draw.bounds.center.distance_squared(camera.eye);
        blended.sort_by(|a, b| distance(b).total_cmp(&distance(a)));

        self.update_frame(commands, resources, &frame);

        // The shadow map and the depth buffer are shared by all submissions.
        let tests = vk::PipelineStageFlags2::EARLY_FRAGMENT_TESTS
            | vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS;
        let to_depth = vk::ImageMemoryBarrier2::default()
            .src_stage_mask(tests | vk::PipelineStageFlags2::FRAGMENT_SHADER)
            .src_access_mask(vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE)
            .dst_stage_mask(tests)
            .dst_access_mask(
                vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_READ
                    | vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE,
            )
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL);
        resources.shadow.barrier(commands, to_depth);
        self.begin(commands, None, &resources.shadow, 1.0);
        let (opaque, tested): (Vec<_>, Vec<_>) =
            casters.partition(|draw| draw.material().surface == Surface::Opaque);
        self.draw(commands, self.shadow_opaque, opaque.into_iter());
        self.draw(commands, self.shadow_alpha_test, tested.into_iter());
        unsafe { raw.cmd_end_rendering(commands) };
        resources.shadow.barrier(
            commands,
            vk::ImageMemoryBarrier2::default()
                .src_stage_mask(tests)
                .src_access_mask(vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::FRAGMENT_SHADER)
                .dst_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ)
                .old_layout(vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL)
                .new_layout(vk::ImageLayout::DEPTH_READ_ONLY_OPTIMAL),
        );

        image.begin_rendering(commands);
        resources.depth.barrier(commands, to_depth);
        let color = (image, light.background);
        self.begin(commands, Some(color), &resources.depth, 0.0);
        self.draw(commands, self.opaque, of(Surface::Opaque));
        self.draw(commands, self.alpha_test, of(Surface::AlphaTest));
        self.draw(commands, self.blend, blended.into_iter());
        unsafe { raw.cmd_end_rendering(commands) };
        image.end_rendering(commands, shared);
    }

    /// Written by the GPU, so frames that are still running keep their own values.
    fn update_frame(&self, commands: vk::CommandBuffer, resources: &Resources, frame: &FrameData) {
        let raw = &self.device.raw;
        let bytes = unsafe {
            // `FrameData` is `repr(C)` and consists of floats only, so it has no padding.
            std::slice::from_raw_parts((&raw const *frame).cast::<u8>(), size_of::<FrameData>())
        };
        let shaders =
            vk::PipelineStageFlags2::VERTEX_SHADER | vk::PipelineStageFlags2::FRAGMENT_SHADER;
        let copy = vk::PipelineStageFlags2::ALL_TRANSFER;
        let before = [vk::MemoryBarrier2::default()
            .src_stage_mask(shaders)
            .dst_stage_mask(copy)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)];
        let after = [vk::MemoryBarrier2::default()
            .src_stage_mask(copy)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(shaders)
            .dst_access_mask(vk::AccessFlags2::UNIFORM_READ)];
        unsafe {
            let info = vk::DependencyInfo::default().memory_barriers(&before);
            raw.cmd_pipeline_barrier2(commands, &info);
            raw.cmd_update_buffer(commands, resources.frame.raw, 0, bytes);
            let info = vk::DependencyInfo::default().memory_barriers(&after);
            raw.cmd_pipeline_barrier2(commands, &info);
        }
    }

    /// Clears and starts a pass over a whole depth image, and a colour image of the same size.
    fn begin(
        &self,
        commands: vk::CommandBuffer,
        color: Option<(&Image, Vec3)>,
        depth: &Image,
        clear_depth: f32,
    ) {
        let raw = &self.device.raw;
        let colors = color.map(|(image, clear)| {
            vk::RenderingAttachmentInfo::default()
                .image_view(image.view)
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::STORE)
                .clear_value(vk::ClearValue {
                    color: vk::ClearColorValue {
                        float32: clear.extend(1.0).to_array(),
                    },
                })
        });
        let depth_attachment = vk::RenderingAttachmentInfo::default()
            .image_view(depth.view)
            .image_layout(vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::STORE)
            .clear_value(vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: clear_depth,
                    stencil: 0,
                },
            });
        let area = vk::Rect2D {
            extent: depth.extent,
            ..Default::default()
        };
        let info = vk::RenderingInfo::default()
            .render_area(area)
            .layer_count(1)
            .color_attachments(colors.as_slice())
            .depth_attachment(&depth_attachment);
        let viewport = vk::Viewport {
            width: area.extent.width as f32,
            height: area.extent.height as f32,
            max_depth: 1.0,
            ..Default::default()
        };
        unsafe {
            raw.cmd_begin_rendering(commands, &info);
            raw.cmd_set_viewport(commands, 0, &[viewport]);
            raw.cmd_set_scissor(commands, 0, &[area]);
        }
    }

    fn draw<'a>(
        &self,
        commands: vk::CommandBuffer,
        pipeline: vk::Pipeline,
        draws: impl Iterator<Item = &'a Draw<'a>>,
    ) {
        let raw = &self.device.raw;
        let graphics = vk::PipelineBindPoint::GRAPHICS;
        let mut bound: Option<&Model> = None;
        unsafe {
            raw.cmd_bind_pipeline(commands, graphics, pipeline);
            let sets = [self.frame_set];
            raw.cmd_bind_descriptor_sets(commands, graphics, self.layout, 0, &sets, &[]);
        }
        for draw in draws {
            let Draw { model, mesh, .. } = draw;
            let material = draw.material();
            let mut flags = 0;
            for (flag, set) in [
                (NORMAL_MAP, material.normal_map.is_some()),
                (DETAIL_MAP, material.detail_map.is_some()),
                (LAYERS, material.layers.is_some()),
                (
                    LAYERS_FROM_TOP,
                    material
                        .layers
                        .is_some_and(|l| l.projection == Projection::Top),
                ),
            ] {
                flags |= if set { flag } else { 0 };
            }
            let constants = Constants {
                model: draw.world,
                ambient: material.ambient,
                diffuse: material.diffuse,
                specular: material.specular,
                shininess: material.shininess,
                emissive: material.emissive,
                alpha_ref: material.alpha_ref,
                detail_scale: material.detail_scale,
                flags,
                layer_scales: material.layers.map_or([Vec2::ONE; 4], |l| l.scales),
            };
            unsafe {
                if !bound.is_some_and(|bound| std::ptr::eq(bound, *model)) {
                    raw.cmd_bind_vertex_buffers(commands, 0, &[model.vertices.raw], &[0]);
                    let indices = model.indices.raw;
                    raw.cmd_bind_index_buffer(commands, indices, 0, vk::IndexType::UINT16);
                    bound = Some(model);
                }
                raw.cmd_bind_descriptor_sets(commands, graphics, self.layout, 1, &[draw.set], &[]);
                // `repr(C)` with 4-byte members after the matrix, and a size that is a multiple
                // of 16, so it has no padding.
                let bytes = std::slice::from_raw_parts(
                    (&raw const constants).cast::<u8>(),
                    size_of::<Constants>(),
                );
                raw.cmd_push_constants(commands, self.layout, CONSTANT_STAGES, 0, bytes);
                let first_vertex = mesh.first_vertex as i32;
                let (count, first) = (mesh.index_count, mesh.first_index);
                raw.cmd_draw_indexed(commands, count, 1, first, first_vertex, 0);
            }
        }
    }
}

impl Drop for SceneRenderer {
    fn drop(&mut self) {
        let raw = &self.device.raw;
        unsafe {
            raw.destroy_descriptor_pool(self.pool, None);
            for pipeline in [
                self.opaque,
                self.alpha_test,
                self.blend,
                self.shadow_opaque,
                self.shadow_alpha_test,
            ] {
                raw.destroy_pipeline(pipeline, None);
            }
            raw.destroy_pipeline_layout(self.layout, None);
            raw.destroy_descriptor_set_layout(self.material_layout, None);
            raw.destroy_descriptor_set_layout(self.frame_layout, None);
            raw.destroy_sampler(self.shadow_sampler, None);
            raw.destroy_sampler(self.sampler, None);
        }
    }
}

fn depth_image(
    device: &Arc<Device>,
    extent: vk::Extent2D,
    usage: vk::ImageUsageFlags,
) -> Result<Image> {
    let desc = ImageDesc {
        format: DEPTH_FORMAT,
        extent,
        levels: 1,
        usage: vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | usage,
        view_formats: &[],
        memory: Memory::Private,
    };
    Image::new(device, &desc)
}

/// All meshes whose distance from the camera is within their limits.
fn visible<'a>(instances: &[Instance<'a>], eye: Vec3) -> Vec<Draw<'a>> {
    let mut draws = Vec::new();
    for instance in instances {
        let model = instance.model;
        let world = model.to_world(&instance.root, instance.transforms);
        for (mesh, bounds) in &model.meshes {
            let world = world[mesh.node];
            let bounds = bounds.transformed(&world);
            let (from, to) = mesh.distances;
            let distance = bounds.center.distance(eye);
            if distance >= from && distance < to {
                draws.push(Draw {
                    model,
                    mesh,
                    set: model.sets[mesh.material],
                    world,
                    bounds,
                });
            }
        }
    }
    draws
}

/// World to the shadow map's clip space.
fn shadow_projection(light: &Light, sun: Vec3) -> Mat4 {
    let radius = light.shadow_radius;
    let up = if sun.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    let to_light = rh::view::look_to_mat4(Vec3::ZERO, -sun, up);
    // Moves in steps of whole texels, so that edges do not flicker when the centre moves.
    let texel = 2.0 * radius / SHADOW_SIZE as f32;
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

/// The planes that bound a clip space, pointing inwards. Without the far one.
fn planes(projection: &Mat4) -> [Vec4; 5] {
    let row = |i| projection.row(i);
    let planes = [
        row(3) + row(0),
        row(3) - row(0),
        row(3) + row(1),
        row(3) - row(1),
        row(3) - row(2),
    ];
    planes.map(|plane| plane / plane.truncate().length())
}

fn inside(planes: &[Vec4], sphere: &Sphere) -> bool {
    let center = sphere.center.extend(1.0);
    planes
        .iter()
        .all(|plane| plane.dot(center) >= -sphere.radius)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn culling_keeps_what_the_camera_sees() {
        let projection = rh::proj::vulkan::perspective_infinite_reverse(1.0, 1.0, 0.1);
        let view = rh::view::look_to_mat4(Vec3::ZERO, Vec3::Z, Vec3::Y);
        let planes = planes(&(projection * view));
        let seen = |x, y, z, radius| {
            let center = Vec3::new(x, y, z);
            inside(&planes, &Sphere { center, radius })
        };
        assert!(seen(0., 0., 10., 1.));
        assert!(seen(0., 0., 1e6, 1.));
        assert!(!seen(0., 0., -10., 1.));
        // The view is 5.46 wide to each side at a distance of 10.
        for (x, y) in [(1., 0.), (-1., 0.), (0., 1.), (0., -1.)] {
            assert!(seen(x * 6., y * 6., 10., 1.));
            assert!(!seen(x * 7., y * 7., 10., 1.));
        }
    }

    #[test]
    fn shadow_box_covers_its_radius_and_what_is_towards_the_sun() {
        let light = Light {
            shadow_center: Vec3::new(100., 5., -40.),
            shadow_radius: 20.,
            ..Default::default()
        };
        let sun = light.sun_direction.normalize();
        let projection = shadow_projection(&light, sun);
        let depth = |point| {
            let at = projection.project_point3(point);
            (at.abs().max_element() <= 1. && at.z >= 0.).then_some(at.z)
        };
        let center = depth(light.shadow_center).unwrap();
        // Closer to the sun is closer to 0.
        assert!(depth(light.shadow_center + sun * 200.).unwrap() < center);
        assert!(depth(light.shadow_center - sun * 19.).unwrap() > center);
        assert!(depth(light.shadow_center + sun.any_orthonormal_vector() * 19.).is_some());
        assert!(depth(light.shadow_center + sun.any_orthonormal_vector() * 40.).is_none());
    }
}
