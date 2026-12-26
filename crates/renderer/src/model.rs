//! A model in GPU memory.

use std::sync::Arc;

use ash::vk;
use glam::{Mat4, Vec2, Vec3};

use crate::buffer::Buffer;
use crate::frame::{BLEND, FOLIAGE};
use crate::mirrors::{Glass, glasses};
use crate::scene::{
    Foliage, FoliageKind, Material, ModelData, Node, Projection, Seed, Surface, Texture,
};
use crate::storage::{GpuLod, GpuMaterial, GpuMesh, MAX_LODS, Parts, Pattern, Storage, WHITE};
use crate::{Commands, Device, Image, ImageDesc, Result, SceneRenderer};

// Match the constants in scene.glsl.
const NORMAL_MAP: u32 = 1;
const DETAIL_MAP: u32 = 2;
const LAYERS: u32 = 4;
const LAYERS_FROM_TOP: u32 = 8;
const SHINE_MAP: u32 = 16;
const DETAIL_NORMAL_MAP: u32 = 32;
const GLASS: u32 = 64;
const IS_FOLIAGE: u32 = 128;
const MIRROR: u32 = 256;
/// The first of one flag for each `Lens`.
const LENS: u32 = 512;
// The kinds of meshes.
const LEAVES: u32 = 1;
const TREES: u32 = 2;
const GRASS: u32 = 3;

pub struct Model {
    storage: Arc<Storage>,
    parts: Parts,
    nodes: Vec<Node>,
    meshes: Vec<Item>,
    mirrors: Vec<Glass>,
    _textures: Vec<Image>,
}

/// What the CPU needs to know of a mesh.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Item {
    pub node: usize,
    /// The pipeline that draws it, as in `frame::BUCKETS`.
    pub bucket: usize,
    pub bounds: Bounds,
}

/// A box around a mesh, in the space of its node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bounds {
    pub center: Vec3,
    pub half_size: Vec3,
}

impl Bounds {
    fn around(points: impl Iterator<Item = Vec3>) -> Self {
        let (min, max) = points.fold((Vec3::MAX, Vec3::MIN), |(min, max), point| {
            (min.min(point), max.max(point))
        });
        if min.x > max.x {
            return Self {
                center: Vec3::ZERO,
                half_size: Vec3::ZERO,
            };
        }
        Self {
            center: (min + max) / 2.0,
            half_size: (max - min) / 2.0,
        }
    }

    /// The box along the axes of the new space that contains this one.
    pub fn transformed(&self, matrix: &Mat4) -> Self {
        let [x, y, z] = [matrix.x_axis, matrix.y_axis, matrix.z_axis].map(|a| a.truncate().abs());
        Self {
            center: matrix.transform_point3(self.center),
            half_size: x * self.half_size.x + y * self.half_size.y + z * self.half_size.z,
        }
    }
}

impl Model {
    /// Uploads everything and waits until that is done.
    pub fn new(renderer: &SceneRenderer, data: &ModelData) -> Result<Self> {
        check(data)?;
        let (device, storage) = (&renderer.device, &renderer.storage);
        let mut commands = Commands::new(device)?;
        // Made first, so that `Drop` gives the places back if a later step fails.
        let mut model = Self {
            storage: storage.clone(),
            parts: Parts::default(),
            nodes: data.nodes.clone(),
            meshes: Vec::with_capacity(data.meshes.len()),
            mirrors: glasses(data),
            _textures: Vec::with_capacity(data.textures.len()),
        };
        for texture in &data.textures {
            let texture = upload_texture(device, &mut commands, texture)?;
            model._textures.push(texture);
        }
        model.parts.textures = storage.add_textures(&model._textures)?;

        let first_texture = model.parts.textures.start;
        let materials = data
            .materials
            .iter()
            .map(|m| gpu_material(m, first_texture));
        let materials: Vec<_> = materials.collect();
        let mut arrays = storage.arrays();
        let parts = &mut model.parts;
        parts.vertices = arrays.vertices.add(device, &mut commands, &data.vertices)?;
        parts.indices = arrays.indices.add(device, &mut commands, &data.indices)?;
        parts.materials = arrays.materials.add(device, &mut commands, &materials)?;
        let mut meshes = Vec::with_capacity(data.meshes.len());
        for mesh in &data.meshes {
            let surface = data.materials[mesh.material].surface;
            let lods = mesh.all_lods().map(|lod| GpuLod {
                first_index: parts.indices.start + lod.first_index,
                index_count: lod.index_count,
                error: lod.error,
            });
            let lods: Vec<_> = lods.collect();
            let vertices = &data.vertices[mesh.first_vertex as usize..];
            let used = &data.indices[mesh.index_range()];
            let bounds = Bounds::around(used.iter().map(|i| vertices[*i as usize].position));
            let mut gpu = GpuMesh {
                center: bounds.center,
                first_vertex: parts.vertices.start + mesh.first_vertex,
                half_size: bounds.half_size,
                material: parts.materials.start + mesh.material as u32,
                distances: Vec2::from(mesh.distances),
                lod_count: lods.len() as u32,
                casts_shadows: (mesh.cast_shadows && surface != Surface::Blend).into(),
                ..Default::default()
            };
            gpu.lods[..lods.len()].copy_from_slice(&lods);
            meshes.push(gpu);
            model.meshes.push(Item {
                node: mesh.node,
                bucket: match surface {
                    Surface::Opaque => 0,
                    Surface::AlphaTest => 1,
                    Surface::Blend => BLEND,
                },
                bounds,
            });
        }
        if !data.foliage.is_empty() {
            // Seeds refer to things of their own model.
            let shift = |seed: &Seed, by: u32| Seed {
                source: seed.source + by,
                ..*seed
            };
            let mut seeds = data.seeds.clone();
            parts.leaves = arrays.leaves.add(device, &mut commands, &data.leaves)?;
            for foliage in &data.foliage {
                let (range, by) = match &foliage.kind {
                    FoliageKind::Leaves(_) => continue,
                    FoliageKind::Trees { seeds, .. } => (seeds, parts.leaves.start),
                    FoliageKind::Grass { seeds, .. } => (seeds, parts.materials.start),
                };
                let range = range.start as usize..range.end as usize;
                for (to, from) in seeds[range.clone()].iter_mut().zip(&data.seeds[range]) {
                    *to = shift(from, by);
                }
            }
            parts.seeds = arrays.seeds.add(device, &mut commands, &seeds)?;
            for foliage in &data.foliage {
                let (min, max) = foliage.corners;
                let bounds = Bounds::around([min, max].into_iter());
                let mesh = gpu_foliage(foliage, bounds, parts, |pattern| {
                    arrays.pattern(device, &mut commands, pattern)
                })?;
                meshes.push(mesh);
                model.meshes.push(Item {
                    node: foliage.node,
                    bucket: FOLIAGE,
                    bounds,
                });
            }
        }
        parts.meshes = arrays.meshes.add(device, &mut commands, &meshes)?;
        drop(arrays);
        Ok(model)
    }

    /// Each mesh with its index in the shared buffer.
    pub(crate) fn meshes(&self) -> impl Iterator<Item = (u32, &Item)> {
        (self.parts.meshes.start..).zip(&self.meshes)
    }

    /// The mirrors, with the nodes that they belong to.
    pub(crate) fn mirrors(&self) -> &[Glass] {
        &self.mirrors
    }

    /// The transforms of all nodes as they are in the file, relative to their parents. Change
    /// some and pass them to the renderer to move parts of the model.
    pub fn transforms(&self) -> Vec<Mat4> {
        self.nodes.iter().map(|n| n.transform).collect()
    }

    pub fn node(&self, name: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.name == name)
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
}

impl Drop for Model {
    fn drop(&mut self) {
        self.storage.free(&self.parts);
    }
}

fn gpu_foliage(
    foliage: &Foliage,
    bounds: Bounds,
    parts: &Parts,
    mut place: impl FnMut(Pattern) -> Result<u32>,
) -> Result<GpuMesh> {
    let (kind, first, seeds, items) = match &foliage.kind {
        FoliageKind::Leaves(leaves) => (
            LEAVES,
            parts.leaves.start + leaves.start,
            1,
            leaves.len() as u32,
        ),
        FoliageKind::Trees { seeds, leaves } => (
            TREES,
            parts.seeds.start + seeds.start,
            seeds.len() as u32,
            *leaves,
        ),
        FoliageKind::Grass { seeds, blades } => (
            GRASS,
            parts.seeds.start + seeds.start,
            seeds.len() as u32,
            *blades,
        ),
    };
    let patterns = match foliage.kind {
        FoliageKind::Grass { .. } => [Pattern::Blade, Pattern::SimpleBlade],
        _ => [Pattern::Leaf, Pattern::SimpleLeaf],
    };
    let mut mesh = GpuMesh {
        center: bounds.center,
        half_size: bounds.half_size,
        material: parts.materials.start + foliage.material as u32,
        distances: Vec2::new(0.0, f32::INFINITY),
        lod_count: 2,
        casts_shadows: foliage.cast_shadows.into(),
        kind,
        first,
        seeds,
        items,
        tint: foliage.tint,
        size: foliage.size,
        pictures: Vec2::new(foliage.pictures.0 as f32, foliage.pictures.1 as f32),
        width: foliage.width,
        ..Default::default()
    };
    for (lod, pattern) in mesh.lods.iter_mut().zip(patterns) {
        *lod = GpuLod {
            first_index: place(pattern)?,
            index_count: pattern.indices_per_item() * seeds * items,
            error: 0.0,
        };
    }
    Ok(mesh)
}

fn gpu_material(material: &Material, first_texture: u32) -> GpuMaterial {
    let mut flags = 0;
    let layers = material.layers;
    for (flag, set) in [
        (NORMAL_MAP, material.normal_map.is_some()),
        (DETAIL_MAP, material.detail_map.is_some()),
        (LAYERS, layers.is_some()),
        (
            LAYERS_FROM_TOP,
            layers.is_some_and(|l| l.projection == Projection::Top),
        ),
        (SHINE_MAP, material.shine_map.is_some()),
        (DETAIL_NORMAL_MAP, material.detail_normal_map.is_some()),
        (GLASS, material.glass),
        (IS_FOLIAGE, material.foliage),
        (MIRROR, material.mirror),
    ] {
        flags |= if set { flag } else { 0 };
    }
    if let Some(lens) = material.lens {
        flags |= LENS << lens as u32;
    }
    GpuMaterial {
        albedo: material.color,
        metallic: material.metallic,
        metal_gain: material.metal_gain,
        roughness: material.roughness,
        reflectance: material.reflectance,
        coat: material.coat,
        coat_roughness: material.coat_roughness,
        translucency: material.translucency,
        leaves: material.leaves,
        porosity: material.porosity,
        emissive: material.emissive,
        alpha_ref: material.alpha_ref,
        detail_scale: material.detail_scale,
        flags,
        layer_scales: layers.map_or([Vec2::ONE; 4], |l| l.scales),
        detail_normal_scale: material.detail_normal_scale,
        maps: material
            .maps()
            .map(|map| map.map_or(WHITE, |map| first_texture + map as u32)),
    }
}

/// Checks every reference, so that wrong data gives an error and not undefined behaviour.
fn check(data: &ModelData) -> Result<()> {
    if data.meshes.is_empty() && data.foliage.is_empty() {
        return Err("the model is empty".into());
    }
    check_foliage(data)?;
    for (i, node) in data.nodes.iter().enumerate() {
        if node.parent.is_some_and(|parent| parent >= i) {
            return Err(format!("node {} comes before its parent", node.name).into());
        }
    }
    for (i, mesh) in data.meshes.iter().enumerate() {
        if mesh.all_lods().count() > MAX_LODS {
            return Err(format!("mesh {i} has more than {MAX_LODS} levels of detail").into());
        }
        let vertices = data.vertices.len().checked_sub(mesh.first_vertex as usize);
        let valid = mesh.all_lods().all(|lod| {
            data.indices
                .get(lod.index_range())
                .zip(vertices)
                .is_some_and(|(used, count)| used.iter().all(|i| (*i as usize) < count))
        });
        if !valid || mesh.node >= data.nodes.len() || mesh.material >= data.materials.len() {
            return Err(format!("mesh {i} refers to something that does not exist").into());
        }
    }
    let textures = data.textures.len();
    for (i, material) in data.materials.iter().enumerate() {
        if material.maps().iter().flatten().any(|map| *map >= textures) {
            return Err(format!("material {i} refers to a missing texture").into());
        }
    }
    Ok(())
}

fn check_foliage(data: &ModelData) -> Result<()> {
    let within = |range: &std::ops::Range<u32>, count: usize| {
        range.start < range.end && range.end as usize <= count
    };
    for (i, foliage) in data.foliage.iter().enumerate() {
        let valid = match &foliage.kind {
            FoliageKind::Leaves(leaves) => within(leaves, data.leaves.len()),
            FoliageKind::Trees { seeds, leaves } => {
                *leaves > 0
                    && within(seeds, data.seeds.len())
                    && data.seeds[seeds.start as usize..seeds.end as usize]
                        .iter()
                        .all(|seed| {
                            let end = seed.source.checked_add(*leaves);
                            end.is_some_and(|end| end as usize <= data.leaves.len())
                        })
            }
            FoliageKind::Grass { seeds, blades } => {
                *blades > 0
                    && within(seeds, data.seeds.len())
                    && data.seeds[seeds.start as usize..seeds.end as usize]
                        .iter()
                        .all(|seed| (seed.source as usize) < data.materials.len())
            }
        };
        if !valid
            || foliage.node >= data.nodes.len()
            || foliage.material >= data.materials.len()
            || foliage.pictures.0 == 0
            || foliage.pictures.1 == 0
        {
            return Err(format!("foliage {i} refers to something that does not exist").into());
        }
        if foliage.kind.count() > Pattern::ITEMS as usize {
            return Err(format!("foliage {i} has more than {} parts", Pattern::ITEMS).into());
        }
    }
    Ok(())
}

pub(crate) fn upload_texture(
    device: &Arc<Device>,
    commands: &mut Commands,
    texture: &Texture,
) -> Result<Image> {
    let Texture {
        format,
        width,
        height,
        ref levels,
        ..
    } = *texture;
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
            format: texture.view_format(),
            extent: vk::Extent2D { width, height },
            levels: regions.len() as u32,
            usage: vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED,
            ..Default::default()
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
        Ok(())
    })?;
    commands.wait()?;
    Ok(image)
}
