//! A model in GPU memory.

use std::borrow::Cow;
use std::sync::Arc;

use ash::vk;
use glam::{Mat4, Vec3};

use crate::buffer::Buffer;
use crate::scene::{Material, Mesh, ModelData, Node, Texture};
use crate::{Commands, Device, Image, ImageDesc, Memory, Result, SceneRenderer};

/// Bindings of a material's descriptor set.
pub(crate) const MATERIAL_TEXTURES: usize = 3;

pub struct Model {
    device: Arc<Device>,
    nodes: Vec<Node>,
    materials: Vec<Material>,
    pub(crate) meshes: Vec<(Mesh, Sphere)>,
    pub(crate) vertices: Buffer,
    pub(crate) indices: Buffer,
    _textures: Vec<Image>,
    pool: vk::DescriptorPool,
    /// One per material.
    pub(crate) sets: Vec<vk::DescriptorSet>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sphere {
    pub center: Vec3,
    pub radius: f32,
}

impl Sphere {
    fn around(points: impl Iterator<Item = Vec3> + Clone) -> Self {
        let min = points.clone().fold(Vec3::MAX, Vec3::min);
        let max = points.clone().fold(Vec3::MIN, Vec3::max);
        let center = (min + max) / 2.0;
        let radius = points.map(|p| p.distance(center)).fold(0.0, f32::max);
        Self { center, radius }
    }

    pub fn transformed(&self, matrix: &Mat4) -> Self {
        let axes = [matrix.x_axis, matrix.y_axis, matrix.z_axis];
        let scale = axes.map(|a| a.truncate().length()).into_iter();
        Self {
            center: matrix.transform_point3(self.center),
            radius: self.radius * scale.fold(0.0, f32::max),
        }
    }
}

impl Model {
    /// Uploads everything and waits until that is done.
    pub fn new(renderer: &SceneRenderer, data: &ModelData) -> Result<Self> {
        check(data)?;
        let device = &renderer.device;
        let mut commands = Commands::new(device)?;
        let vertices = unsafe {
            // `Vertex` is `repr(C)` and consists of floats only, so it has no padding.
            let size = size_of_val(&data.vertices[..]);
            std::slice::from_raw_parts(data.vertices.as_ptr().cast::<u8>(), size)
        };
        let indices: Vec<u8> = data.indices.iter().flat_map(|i| i.to_ne_bytes()).collect();
        let vertex_usage = vk::BufferUsageFlags::VERTEX_BUFFER;
        let index_usage = vk::BufferUsageFlags::INDEX_BUFFER;
        let mut model = Self {
            device: device.clone(),
            nodes: data.nodes.clone(),
            materials: data.materials.clone(),
            meshes: Vec::with_capacity(data.meshes.len()),
            vertices: upload_buffer(device, &mut commands, vertices, vertex_usage)?,
            indices: upload_buffer(device, &mut commands, &indices, index_usage)?,
            _textures: Vec::new(),
            pool: vk::DescriptorPool::null(),
            sets: Vec::new(),
        };
        for mesh in &data.meshes {
            let first = mesh.first_index as usize;
            let used = &data.indices[first..first + mesh.index_count as usize];
            let vertices = &data.vertices[mesh.first_vertex as usize..];
            let points = used.iter().map(|i| vertices[usize::from(*i)].position);
            model.meshes.push((*mesh, Sphere::around(points)));
        }
        let mut textures = Vec::with_capacity(data.textures.len() + 1);
        for texture in &data.textures {
            textures.push(upload_texture(device, &mut commands, texture)?);
        }
        // Takes the place of missing textures.
        let white = Texture {
            format: vk::Format::R8G8B8A8_UNORM,
            width: 1,
            height: 1,
            levels: vec![Cow::Borrowed(&[255; 4])],
        };
        textures.push(upload_texture(device, &mut commands, &white)?);
        if !data.materials.is_empty() {
            model.create_sets(renderer, &textures)?;
        }
        model._textures = textures;
        Ok(model)
    }

    /// The transforms of all nodes as they are in the file, relative to their parents. Change
    /// some and pass them to the renderer to move parts of the model.
    pub fn transforms(&self) -> Vec<Mat4> {
        self.nodes.iter().map(|n| n.transform).collect()
    }

    pub fn node(&self, name: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.name == name)
    }

    pub(crate) fn material(&self, mesh: &Mesh) -> &Material {
        &self.materials[mesh.material]
    }

    /// Transforms from each node to the world. `transforms` that are missing are identities.
    pub(crate) fn to_world(&self, root: &Mat4, transforms: &[Mat4]) -> Vec<Mat4> {
        let mut world: Vec<Mat4> = Vec::with_capacity(self.nodes.len());
        for (i, node) in self.nodes.iter().enumerate() {
            let parent = node.parent.map_or(*root, |parent| world[parent]);
            world.push(parent * transforms.get(i).copied().unwrap_or(Mat4::IDENTITY));
        }
        world
    }

    fn create_sets(&mut self, renderer: &SceneRenderer, textures: &[Image]) -> Result<()> {
        let raw = &self.device.raw;
        let count = self.materials.len() as u32;
        let sizes = [vk::DescriptorPoolSize {
            ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
            descriptor_count: count * MATERIAL_TEXTURES as u32,
        }];
        let info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(count)
            .pool_sizes(&sizes);
        let layouts = vec![renderer.material_layout; count as usize];
        unsafe {
            self.pool = raw.create_descriptor_pool(&info, None)?;
            let info = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(self.pool)
                .set_layouts(&layouts);
            self.sets = raw.allocate_descriptor_sets(&info)?;
        }
        let white = textures.len() - 1;
        for (material, set) in self.materials.iter().zip(&self.sets) {
            let maps: [_; MATERIAL_TEXTURES] = [
                material.diffuse_map,
                material.normal_map,
                material.detail_map,
            ];
            let images = maps.map(|map| {
                vk::DescriptorImageInfo::default()
                    .sampler(renderer.sampler)
                    .image_view(textures[map.unwrap_or(white)].view)
                    .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            });
            let write = vk::WriteDescriptorSet::default()
                .dst_set(*set)
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .image_info(&images);
            unsafe { raw.update_descriptor_sets(&[write], &[]) };
        }
        Ok(())
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        unsafe { self.device.raw.destroy_descriptor_pool(self.pool, None) };
    }
}

/// Checks every reference, so that wrong data gives an error and not undefined behaviour.
fn check(data: &ModelData) -> Result<()> {
    if data.vertices.is_empty() || data.indices.is_empty() {
        return Err("the model is empty".into());
    }
    for (i, node) in data.nodes.iter().enumerate() {
        if node.parent.is_some_and(|parent| parent >= i) {
            return Err(format!("node {} comes before its parent", node.name).into());
        }
    }
    for (i, mesh) in data.meshes.iter().enumerate() {
        let first = mesh.first_index as usize;
        let vertices = data.vertices.len().checked_sub(mesh.first_vertex as usize);
        let valid = data
            .indices
            .get(first..first + mesh.index_count as usize)
            .zip(vertices)
            .is_some_and(|(used, count)| used.iter().all(|i| usize::from(*i) < count));
        if !valid || mesh.node >= data.nodes.len() || mesh.material >= data.materials.len() {
            return Err(format!("mesh {i} refers to something that does not exist").into());
        }
    }
    let textures = data.textures.len();
    for (i, material) in data.materials.iter().enumerate() {
        let maps = [
            material.diffuse_map,
            material.normal_map,
            material.detail_map,
        ];
        if maps.iter().flatten().any(|map| *map >= textures) {
            return Err(format!("material {i} refers to a missing texture").into());
        }
    }
    Ok(())
}

fn upload_buffer(
    device: &Arc<Device>,
    commands: &mut Commands,
    data: &[u8],
    usage: vk::BufferUsageFlags,
) -> Result<Buffer> {
    let size = data.len() as u64;
    let staging = Buffer::staging(device, data)?;
    let buffer = Buffer::new(device, size, usage | vk::BufferUsageFlags::TRANSFER_DST)?;
    commands.submit(|commands| {
        let region = [vk::BufferCopy {
            size,
            ..Default::default()
        }];
        let barrier = [vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::VERTEX_INPUT)
            .dst_access_mask(vk::AccessFlags2::MEMORY_READ)];
        let barrier = vk::DependencyInfo::default().memory_barriers(&barrier);
        unsafe {
            let raw = &device.raw;
            raw.cmd_copy_buffer(commands, staging.raw, buffer.raw, &region);
            raw.cmd_pipeline_barrier2(commands, &barrier);
        }
    })?;
    commands.wait()?;
    Ok(buffer)
}

fn upload_texture(
    device: &Arc<Device>,
    commands: &mut Commands,
    texture: &Texture,
) -> Result<Image> {
    let Texture {
        format,
        width,
        height,
        ref levels,
    } = *texture;
    let compressed = !matches!(
        format,
        vk::Format::R8G8B8A8_UNORM | vk::Format::B8G8R8A8_UNORM
    );
    if compressed && !device.compressed_textures {
        return Err("the device does not support compressed textures".into());
    }
    let mut data = Vec::new();
    let mut regions = Vec::new();
    for (level, bytes) in (0..).zip(levels) {
        let (width, height) = ((width >> level).max(1), (height >> level).max(1));
        if Texture::level_size(format, width, height) != Some(bytes.len()) {
            return Err(format!("wrong size of level {level} of a {format:?} texture").into());
        }
        regions.push(
            vk::BufferImageCopy::default()
                // All sizes are multiples of a block, so the offset is aligned.
                .buffer_offset(data.len() as u64)
                .image_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: level,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .image_extent(vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                }),
        );
        data.extend_from_slice(bytes);
    }
    let largest = width.max(height).checked_ilog2();
    if largest.is_none_or(|l| regions.is_empty() || regions.len() as u32 > l + 1) {
        return Err(format!("{width}x{height} texture with {} levels", regions.len()).into());
    }
    let staging = Buffer::staging(device, &data)?;
    let image = Image::new(
        device,
        &ImageDesc {
            format,
            extent: vk::Extent2D { width, height },
            levels: regions.len() as u32,
            usage: vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED,
            view_formats: &[],
            memory: Memory::Private,
        },
    )?;
    commands.submit(|commands| {
        image.barrier(
            commands,
            vk::ImageMemoryBarrier2::default()
                .dst_stage_mask(vk::PipelineStageFlags2::COPY)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL),
        );
        unsafe {
            device.raw.cmd_copy_buffer_to_image(
                commands,
                staging.raw,
                image.raw,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &regions,
            );
        }
        image.barrier(
            commands,
            vk::ImageMemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::COPY)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::FRAGMENT_SHADER)
                .dst_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ)
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL),
        );
    })?;
    commands.wait()?;
    Ok(image)
}
