//! A model in GPU memory.

use std::ops::Range;
use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3};

use crate::frame::{BLEND, FOLIAGE, IMPOSTOR};
use crate::mirrors::{Glass, glasses};
use crate::scene::{Foliage, FoliageKind, Material, ModelData, Node, Projection, Seed, Surface};
use crate::storage::{
    Adder, GpuLod, GpuMaterial, GpuMesh, MAX_LODS, Parts, Pattern, Storage, WHITE,
};
use crate::upload::SharedTexture;
use crate::{Result, SceneRenderer};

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
const IMPOSTORS: u32 = 4;

/// Its geometry may be that of other models, too, and so may its textures.
pub struct Model {
    geometry: Arc<Geometry>,
    /// Only the materials and meshes.
    own: OwnParts,
    _textures: Vec<SharedTexture>,
}

/// Gives its parts back in the end.
struct OwnParts {
    storage: Arc<Storage>,
    parts: Parts,
}

impl Drop for OwnParts {
    fn drop(&mut self) {
        self.storage.free(&self.parts);
    }
}

/// What models with other materials can share.
struct Geometry {
    storage: Arc<Storage>,
    /// Without materials and meshes.
    parts: Parts,
    nodes: Vec<Node>,
    items: Vec<Item>,
    mirrors: Vec<Glass>,
    body_box: Option<(Vec3, Vec3)>,
    /// With numbers of materials that start at 0.
    meshes: Vec<GpuMesh>,
}

/// What the CPU needs to know of a mesh.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Item {
    pub node: usize,
    /// The pipeline that draws it, as in `frame::BUCKETS`.
    pub bucket: usize,
    pub bounds: Bounds,
    pub hidden: bool,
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
        renderer.uploader().model(data, &[])
    }

    /// See [`crate::Uploader::model`].
    pub(crate) fn upload(
        storage: &Arc<Storage>,
        data: &ModelData,
        textures: &[SharedTexture],
    ) -> Result<Self> {
        check(data, textures.len())?;
        let mut adder = storage.adder()?;
        // These are made first, so that `Drop` gives the places back if a later step fails.
        let mut geometry = Geometry {
            storage: storage.clone(),
            parts: Parts::default(),
            nodes: data.nodes.clone(),
            items: Vec::with_capacity(data.meshes.len()),
            mirrors: glasses(data),
            body_box: None,
            meshes: Vec::with_capacity(data.meshes.len()),
        };
        let mut own = OwnParts {
            storage: storage.clone(),
            parts: Parts::default(),
        };
        own.parts.materials = add_materials(&mut adder, data, textures)?;
        let first_material = own.parts.materials.start;

        let parts = &mut geometry.parts;
        parts.vertices = adder.add(|arrays| &mut arrays.vertices, &data.vertices)?;
        parts.indices = adder.add(|arrays| &mut arrays.indices, &data.indices)?;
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
                material: mesh.material as u32,
                distances: Vec2::from(mesh.distances),
                lod_count: lods.len() as u32,
                casts_shadows: (mesh.cast_shadows && surface != Surface::Blend).into(),
                stand_in: data.stand_in,
                ..Default::default()
            };
            gpu.lods[..lods.len()].copy_from_slice(&lods);
            geometry.meshes.push(gpu);
            geometry.items.push(Item {
                node: mesh.node,
                bucket: match surface {
                    Surface::Opaque => 0,
                    Surface::AlphaTest => 1,
                    Surface::Blend => BLEND,
                },
                bounds,
                hidden: mesh.hidden,
            });
        }
        if !data.foliage.is_empty() {
            // Seeds refer to things of their own model.
            let shift = |seed: &Seed, by: u32| Seed {
                source: seed.source + by,
                ..*seed
            };
            let mut seeds = data.seeds.clone();
            parts.leaves = adder.add(|arrays| &mut arrays.leaves, &data.leaves)?;
            for foliage in &data.foliage {
                let (range, by) = match &foliage.kind {
                    FoliageKind::Leaves(_) => continue,
                    FoliageKind::Trees { seeds, .. } => (seeds, parts.leaves.start),
                    FoliageKind::Grass { seeds, .. } | FoliageKind::Impostors { seeds } => {
                        (seeds, first_material)
                    }
                };
                let range = range.start as usize..range.end as usize;
                for (to, from) in seeds[range.clone()].iter_mut().zip(&data.seeds[range]) {
                    *to = shift(from, by);
                }
            }
            parts.seeds = adder.add(|arrays| &mut arrays.seeds, &seeds)?;
            for foliage in &data.foliage {
                let (min, max) = foliage.corners;
                let bounds = Bounds::around([min, max].into_iter());
                let mesh = gpu_foliage(foliage, bounds, parts, |pattern| adder.pattern(pattern))?;
                geometry.meshes.push(mesh);
                geometry.items.push(Item {
                    node: foliage.node,
                    bucket: match foliage.kind {
                        FoliageKind::Impostors { .. } => IMPOSTOR,
                        _ => FOLIAGE,
                    },
                    bounds,
                    hidden: false,
                });
            }
        }
        geometry.body_box = body_box(&geometry.nodes, &geometry.items);
        Self::finish(&mut adder, Arc::new(geometry), own, textures)
    }

    /// See [`crate::Uploader::painted`].
    pub(crate) fn paint(&self, data: &ModelData, textures: &[SharedTexture]) -> Result<Self> {
        let geometry = &self.geometry;
        let count = self.own.parts.materials.len();
        if data.materials.len() != count || data.nodes.len() != geometry.nodes.len() {
            return Err("this is another model".into());
        }
        if geometry
            .items
            .iter()
            .any(|item| matches!(item.bucket, FOLIAGE | IMPOSTOR))
        {
            return Err("plants can not be painted".into());
        }
        check_materials(data, textures.len())?;
        let mut adder = geometry.storage.adder()?;
        let mut own = OwnParts {
            storage: geometry.storage.clone(),
            parts: Parts::default(),
        };
        own.parts.materials = add_materials(&mut adder, data, textures)?;
        Self::finish(&mut adder, geometry.clone(), own, textures)
    }

    fn finish(
        adder: &mut Adder,
        geometry: Arc<Geometry>,
        mut own: OwnParts,
        textures: &[SharedTexture],
    ) -> Result<Self> {
        let first = own.parts.materials.start;
        let meshes = geometry.meshes.iter().map(|mesh| GpuMesh {
            material: first + mesh.material,
            ..*mesh
        });
        let meshes: Vec<_> = meshes.collect();
        own.parts.meshes = adder.add(|arrays| &mut arrays.meshes, &meshes)?;
        Ok(Self {
            geometry,
            own,
            _textures: textures.to_vec(),
        })
    }

    /// Another one for each model at a time.
    pub(crate) fn number(&self) -> u32 {
        self.own.parts.meshes.start
    }

    /// Each mesh with its index in the shared buffer.
    pub(crate) fn meshes(&self) -> impl Iterator<Item = (u32, &Item)> {
        (self.own.parts.meshes.start..).zip(&self.geometry.items)
    }

    /// The mirrors, with the nodes that they belong to.
    pub(crate) fn mirrors(&self) -> &[Glass] {
        &self.geometry.mirrors
    }

    /// The middle of the box around it, and half of its size. All nodes are as in the file, so that turning wheels do
    /// not change it. Else shade and reflections would tremble. `None` if there is nothing solid.
    pub(crate) fn body_box(&self) -> Option<(Vec3, Vec3)> {
        self.geometry.body_box
    }

    /// The transforms of all nodes as they are in the file, relative to their parents. Change
    /// some and pass them to the renderer to move parts of the model.
    pub fn transforms(&self) -> Vec<Mat4> {
        self.geometry.nodes.iter().map(|n| n.transform).collect()
    }

    pub fn node(&self, name: &str) -> Option<usize> {
        self.geometry.nodes.iter().position(|n| n.name == name)
    }

    /// Transforms from each node to the world. `transforms` that are missing are identities.
    pub(crate) fn to_world(&self, root: &Mat4, transforms: &[Mat4]) -> Vec<Mat4> {
        to_world(&self.geometry.nodes, root, transforms.iter().copied())
    }
}

impl Drop for Geometry {
    fn drop(&mut self) {
        self.storage.free(&self.parts);
    }
}

fn to_world(nodes: &[Node], root: &Mat4, transforms: impl Iterator<Item = Mat4>) -> Vec<Mat4> {
    let mut world: Vec<Mat4> = Vec::with_capacity(nodes.len());
    let transforms = transforms.chain(std::iter::repeat(Mat4::IDENTITY));
    for (node, transform) in nodes.iter().zip(transforms) {
        let parent = node.parent.map_or(*root, |parent| world[parent]);
        world.push(parent * transform);
    }
    world
}

fn body_box(nodes: &[Node], items: &[Item]) -> Option<(Vec3, Vec3)> {
    let to_model = to_world(nodes, &Mat4::IDENTITY, nodes.iter().map(|n| n.transform));
    let start = (Vec3::MAX, Vec3::MIN);
    let solid = items
        .iter()
        .filter(|item| item.bucket != BLEND && !item.hidden);
    let (low, high) = solid.fold(start, |(low, high), item| {
        let Bounds { center, half_size } = item.bounds.transformed(&to_model[item.node]);
        (low.min(center - half_size), high.max(center + half_size))
    });
    (low.x < high.x).then_some(((low + high) / 2.0, (high - low) / 2.0))
}

fn add_materials(
    adder: &mut Adder,
    data: &ModelData,
    textures: &[SharedTexture],
) -> Result<Range<u32>> {
    let materials = data.materials.iter().map(|m| gpu_material(m, textures));
    adder.add(
        |arrays| &mut arrays.materials,
        &materials.collect::<Vec<_>>(),
    )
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
        FoliageKind::Impostors { seeds } => (
            IMPOSTORS,
            parts.seeds.start + seeds.start,
            seeds.len() as u32,
            1,
        ),
    };
    let patterns = match foliage.kind {
        FoliageKind::Grass { .. } => [Pattern::Blade, Pattern::SimpleBlade],
        FoliageKind::Impostors { .. } => [Pattern::Quad; 2],
        _ => [Pattern::Leaf, Pattern::SimpleLeaf],
    };
    let mut mesh = GpuMesh {
        center: bounds.center,
        half_size: bounds.half_size,
        material: foliage.material as u32,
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
        stand_in: foliage.stand_in,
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

fn gpu_material(material: &Material, textures: &[SharedTexture]) -> GpuMaterial {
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
        gloss: material.gloss,
        unused: 0,
        emissive: material.emissive,
        alpha_ref: material.alpha_ref,
        detail_scale: material.detail_scale,
        flags,
        layer_scales: layers.map_or([Vec2::ONE; 4], |l| l.scales),
        detail_normal_scale: material.detail_normal_scale,
        maps: material
            .maps()
            .map(|map| map.map_or(WHITE, |map| textures[map].place())),
    }
}

/// Checks every reference, so that wrong data gives an error and not undefined behaviour.
fn check(data: &ModelData, textures: usize) -> Result<()> {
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
    check_materials(data, textures)
}

fn check_materials(data: &ModelData, textures: usize) -> Result<()> {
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
            FoliageKind::Impostors { seeds } => {
                within(seeds, data.seeds.len())
                    && data.seeds[seeds.start as usize..seeds.end as usize]
                        .iter()
                        .all(|seed| {
                            let material = data.materials.get(seed.source as usize);
                            material.is_some_and(|m| {
                                m.diffuse_map.is_some()
                                    && m.normal_map.is_some()
                                    && m.shine_map.is_some()
                            })
                        })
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
