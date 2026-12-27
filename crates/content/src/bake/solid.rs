//! What blocks and reflects light, simplified for rays.

use std::f32::consts::PI;
use std::sync::Arc;

use acvk_renderer::scene::{FoliageKind, Material, ModelData, Surface};
use glam::{Mat4, Vec2, Vec3, Vec4};

use super::bvh::{Hit, Tree, Triangle};
use super::parallel;
use super::texels::Small;

/// Meshes are taken as they look from so far away.
const DISTANCE: f32 = 30.0;
/// And no level of detail that is off by more.
const ERROR: f32 = 0.05;
/// So many leaves stand for all leaves of a tree. They are larger to make up for it.
const LEAVES: usize = 600;

/// How many of the rays a leaf stops. The others stand for the light that comes through it.
const LEAF: f32 = 0.6;

/// Collects models.
#[derive(Default)]
pub struct Builder {
    triangles: Vec<Triangle>,
    /// For each triangle, by its tag.
    looks: Vec<Look>,
    paints: Vec<Paint>,
}

#[derive(Clone, Copy)]
struct Look {
    paint: u32,
    uv: [Vec2; 3],
}

/// A material.
struct Paint {
    color: Option<Arc<Small>>,
    /// Multiplies the texture.
    factor: Vec3,
    /// Multiplies the texture where its alpha is 0.
    detail: Vec3,
    /// The share of light that comes through depends on the texture's alpha.
    cut_out: bool,
    /// Both sides look the same.
    leaf: bool,
}

pub struct Solid {
    pub tree: Tree,
    looks: Vec<Look>,
    paints: Vec<Paint>,
}

impl Paint {
    fn new(material: &Material, small: &[Option<Arc<Small>>]) -> Self {
        let mean = |map: Option<usize>| {
            let mean = map
                .and_then(|map| small[map].as_ref())
                .map(|small| small.mean);
            mean.unwrap_or(Vec4::ONE)
        };
        let mut factor = Vec3::splat(material.color);
        if material.metallic > 0.5 {
            factor *= material.metal_gain;
        }
        if let Some(layers) = &material.layers {
            let mask = mean(Some(layers.mask));
            factor *= (0..4)
                .map(|i| mean(layers.maps[i]).truncate() * mask[i])
                .sum::<Vec3>();
        }
        let unknown = material.diffuse_map.is_some_and(|map| small[map].is_none());
        Self {
            color: material.diffuse_map.and_then(|map| small[map].clone()),
            factor: if unknown { factor * 0.3 } else { factor },
            detail: mean(material.detail_map).truncate(),
            cut_out: material.surface == Surface::AlphaTest,
            leaf: material.foliage || material.leaves > 0.0,
        }
    }
}

/// Those of a model, in its order.
pub fn small_textures(model: &ModelData) -> Vec<Option<Arc<Small>>> {
    let textures = &model.textures;
    parallel(textures.len(), 1, |range| {
        Small::new(&textures[range.start]).map(Arc::new)
    })
}

impl Builder {
    /// Adds a model at some places. Clear and blended things are left out, and grass.
    pub fn add(&mut self, model: &ModelData, roots: &[Mat4]) {
        self.add_some(model, &small_textures(model), roots, |_| true);
    }

    /// Only what belongs to some of the nodes. `small` is from `small_textures`.
    pub fn add_some(
        &mut self,
        model: &ModelData,
        small: &[Option<Arc<Small>>],
        roots: &[Mat4],
        used: impl Fn(usize) -> bool,
    ) {
        let first_paint = self.paints.len() as u32;
        let paints = model.materials.iter().map(|m| Paint::new(m, small));
        self.paints.extend(paints);
        for root in roots {
            let mut nodes: Vec<Mat4> = Vec::with_capacity(model.nodes.len());
            for node in &model.nodes {
                let parent = node.parent.map_or(*root, |parent| nodes[parent]);
                nodes.push(parent * node.transform);
            }
            self.meshes(model, &nodes, first_paint, &used);
            self.leaves(model, &nodes, first_paint);
        }
    }

    fn meshes(
        &mut self,
        model: &ModelData,
        nodes: &[Mat4],
        first_paint: u32,
        used: impl Fn(usize) -> bool,
    ) {
        for mesh in &model.meshes {
            let near = mesh.distances.0 <= DISTANCE && DISTANCE < mesh.distances.1;
            if !near || !used(mesh.node) || model.materials[mesh.material].surface == Surface::Blend
            {
                continue;
            }
            let lod = mesh.lods.iter().rev().find(|lod| lod.error <= ERROR);
            let range = lod.map_or(mesh.index_range(), |lod| lod.index_range());
            let vertices = &model.vertices[mesh.first_vertex as usize..];
            let to_world = nodes[mesh.node];
            for corners in model.indices[range].as_chunks::<3>().0 {
                let corners = corners.map(|i| &vertices[i as usize]);
                let places = corners.map(|v| to_world.transform_point3(v.position));
                let uv = corners.map(|v| v.uv);
                self.push(places, uv, first_paint + mesh.material as u32);
            }
        }
    }

    fn push(&mut self, corners: [Vec3; 3], uv: [Vec2; 3], paint: u32) {
        let tag = self.looks.len() as u32;
        self.triangles.push(Triangle::new(corners, tag));
        self.looks.push(Look { paint, uv });
    }

    fn leaves(&mut self, model: &ModelData, nodes: &[Mat4], first_paint: u32) {
        let of_leaves = |kind: &FoliageKind| match kind {
            FoliageKind::Leaves(leaves) => Some(leaves.clone()),
            _ => None,
        };
        let all = model.foliage.iter().filter_map(|f| of_leaves(&f.kind));
        let all: usize = all.map(|leaves| leaves.len()).sum();
        for foliage in &model.foliage {
            let Some(leaves) = of_leaves(&foliage.kind) else {
                continue;
            };
            // Any first part of the list looks like the whole.
            let count = (leaves.len() * LEAVES).div_ceil(all.max(LEAVES));
            let larger = (leaves.len() as f32 / count as f32).sqrt();
            let paint = first_paint + foliage.material as u32;
            let first = self.paints[paint as usize].color.take();
            if let Some(texture) = first {
                // Of the whole texture, as the leaf's shape already leaves the rest out.
                let mean = texture.mean.truncate();
                self.paints[paint as usize].factor *= mean * foliage.tint;
            }
            let to_world = nodes[foliage.node];
            let list = &model.leaves[leaves.start as usize..][..count];
            for leaf in list {
                let along = leaf.along * larger;
                let side = along.cross(leaf.up) * 0.5 * foliage.width;
                let (tip, widest) = (leaf.position + along, leaf.position + along * 0.5);
                let points = [leaf.position, widest + side, tip, widest - side];
                let [a, b, c, d] = points.map(|p| to_world.transform_point3(p));
                self.push([a, b, c], [Vec2::ZERO; 3], paint);
                self.push([a, c, d], [Vec2::ZERO; 3], paint);
            }
        }
    }

    pub fn triangles(&self) -> &[Triangle] {
        &self.triangles
    }

    /// The same for models that are the same, apart from their colours.
    pub fn digest(&self, digest: &mut super::Digest) {
        for triangle in &self.triangles {
            let [a, b] = triangle.sides;
            for v in [triangle.corner, a, b] {
                digest.add_vector(v);
            }
        }
        for look in &self.looks {
            digest.add(look.paint);
        }
        for paint in &self.paints {
            let mean = paint.color.as_ref().map_or(Vec4::ONE, |small| small.mean);
            digest.add(mean.w.to_bits());
            digest.add(u32::from(paint.cut_out) + 2 * u32::from(paint.leaf));
        }
    }

    /// The part that `digest` leaves out.
    pub fn digest_colors(&self, digest: &mut super::Digest) {
        for paint in &self.paints {
            let mean = paint.color.as_ref().map_or(Vec4::ONE, |small| small.mean);
            for color in [paint.factor, paint.detail, mean.truncate()] {
                digest.add_vector(color);
            }
        }
    }

    pub fn build(self) -> Solid {
        Solid {
            tree: Tree::new(self.triangles),
            looks: self.looks,
            paints: self.paints,
        }
    }
}

impl Solid {
    fn look(&self, hit: &Hit) -> (&Paint, Vec2) {
        let look = &self.looks[self.tree.triangles[hit.triangle].tag as usize];
        let [a, b, c] = look.uv;
        let uv = a + (b - a) * hit.at[0] + (c - a) * hit.at[1];
        (&self.paints[look.paint as usize], uv)
    }

    /// Whether a ray stops. Rays pass cut-outs by chance, as often as there are holes.
    fn stops(&self, hit: &Hit, ray: u32) -> bool {
        let (paint, uv) = self.look(hit);
        let covered = if paint.cut_out {
            paint.color.as_ref().map_or(1.0, |color| color.at(uv).w)
        } else if paint.leaf {
            LEAF
        } else {
            return true;
        };
        let mixed = (hit.triangle as u32 ^ ray.rotate_left(20)).wrapping_mul(0x9e37_79b9);
        let chance = (mixed ^ mixed >> 15).wrapping_mul(0x85eb_ca6b) >> 8;
        (chance as f32) < covered * 16_777_216.0
    }

    /// `ray` is any number that differs between rays.
    pub fn hit(&self, from: Vec3, direction: Vec3, most: f32, ray: u32) -> Option<Hit> {
        self.tree
            .hit(from, direction, most, |hit| self.stops(hit, ray))
    }

    pub fn blocked(&self, from: Vec3, direction: Vec3, most: f32, ray: u32) -> bool {
        self.tree
            .blocked(from, direction, most, |hit| self.stops(hit, ray))
    }

    /// The part of the light that the surface reflects.
    pub fn color(&self, hit: &Hit) -> Vec3 {
        let (paint, uv) = self.look(hit);
        let mut color = paint.color.as_ref().map_or(Vec4::ONE, |color| color.at(uv));
        if !paint.cut_out {
            color = (color.truncate() * paint.detail.lerp(Vec3::ONE, color.w)).extend(1.0);
        }
        (color.truncate() * paint.factor).clamp(Vec3::ZERO, Vec3::splat(0.9))
    }

    pub fn is_leaf(&self, hit: &Hit) -> bool {
        self.look(hit).0.leaf
    }

    /// Whether the ray saw the wrong side of a wall, so that it started inside of something.
    pub fn started_inside(&self, hit: &Hit) -> bool {
        let (paint, _) = self.look(hit);
        !hit.front && !paint.cut_out && !paint.leaf
    }

    /// Of the side that was hit, with length 1.
    pub fn normal(&self, hit: &Hit) -> Vec3 {
        let normal = self.tree.triangles[hit.triangle]
            .normal()
            .normalize_or(Vec3::Y);
        if hit.front { normal } else { -normal }
    }
}

/// Directions around a normal, more of them close to it: each stands for the same part of the light that a
/// matt surface gets.
pub fn around(normal: Vec3, count: usize) -> impl Iterator<Item = Vec3> {
    let (across, other) = normal.any_orthonormal_pair();
    (0..count).map(move |i| {
        let part = (i as f32 + 0.5) / count as f32;
        let angle = i as f32 * PI * (3.0 - 5_f32.sqrt());
        let (sin, cos) = angle.sin_cos();
        (across * cos + other * sin) * part.sqrt() + normal * (1.0 - part).sqrt()
    })
}
