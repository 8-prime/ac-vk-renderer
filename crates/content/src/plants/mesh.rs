//! Turns grown trees into models.

use std::f32::consts::TAU;

use acvk_renderer::scene::{
    Foliage, FoliageKind, Lod, Material, Mesh, ModelData, Node, Sway, Vertex,
};
use glam::{Mat4, Vec2, Vec3};

use super::assets::{LEAVES, Pictures, needles};
use super::grow::{Branch, Tree, grow, sway};
use super::species::{Shape, Species};

/// A mesh has at most so many leaves.
const LEAVES_PER_MESH: usize = 1 << 16;

/// A tree that stands at the origin. Also returns its height.
pub fn tree(species: Species, seed: u32, pictures: &Pictures) -> (ModelData<'static>, f32) {
    let shape = species.shape();
    let Tree { branches, leaves } = grow(&shape, seed);
    let spruce = species == Species::Spruce;
    let mut model = ModelData::default();
    model.nodes.push(Node {
        name: species.name().into(),
        parent: None,
        transform: Mat4::IDENTITY,
    });
    model.textures.extend(pictures.bark(spruce));
    model
        .textures
        .push(if spruce { needles() } else { pictures.leaves() });
    model.materials = vec![
        Material {
            diffuse_map: Some(0),
            normal_map: Some(1),
            color: 0.8,
            roughness: 0.9,
            ..Default::default()
        },
        leaf_material(species, 2),
    ];
    bark(&mut model, &branches, &shape);
    let corners = corners(&leaves);
    // Deal them out like cards, so that each mesh has the shape of the whole crown.
    let meshes = leaves.len().div_ceil(LEAVES_PER_MESH).max(1);
    let hands = (0..meshes).map(|i| leaves.iter().skip(i).step_by(meshes).copied());
    for hand in hands {
        let first = model.leaves.len();
        model.leaves.extend(hand);
        let end = model.leaves.len();
        model.foliage.push(Foliage {
            node: 0,
            material: 1,
            kind: FoliageKind::Leaves(first as u32..end as u32),
            corners,
            ..leaf_foliage(species)
        });
    }
    (model, shape.height)
}

pub(super) fn leaf_material(species: Species, texture: usize) -> Material {
    let spruce = species == Species::Spruce;
    Material {
        diffuse_map: Some(texture),
        color: 1.0,
        roughness: if spruce { 0.75 } else { 0.65 },
        reflectance: 0.025,
        translucency: if spruce { 0.15 } else { 0.4 },
        foliage: true,
        ..Default::default()
    }
}

/// With everything that does not depend on the place.
pub(super) fn leaf_foliage(species: Species) -> Foliage {
    let shape = species.shape();
    Foliage {
        node: 0,
        material: 0,
        kind: FoliageKind::Leaves(0..0),
        corners: (Vec3::ZERO, Vec3::ZERO),
        size: shape.leaf_length,
        width: shape.leaf_width,
        pictures: if species == Species::Spruce {
            (1, 1)
        } else {
            LEAVES
        },
        tint: shape.tint.into(),
        cast_shadows: true,
    }
}

/// Around the leaves, with room for the wind and for the large leaves of far trees.
fn corners(leaves: &[acvk_renderer::scene::Leaf]) -> (Vec3, Vec3) {
    let around = |(low, high): (Vec3, Vec3), place| (low.min(place), high.max(place));
    let start = (Vec3::MAX, Vec3::MIN);
    let (low, high) = leaves.iter().map(|leaf| leaf.position).fold(start, around);
    (low - 0.6, high + 0.6)
}

/// How a version of the bark is made: the thinnest branch that it has, and the sides of the thick ones.
const VERSIONS: [(f32, usize); 6] = [
    (0.0, 12),
    (0.004, 8),
    (0.008, 7),
    (0.02, 6),
    (0.05, 5),
    (0.12, 4),
];

fn bark(model: &mut ModelData, branches: &[Branch], shape: &Shape) {
    let mut lods = Vec::new();
    for (thinnest, sides) in VERSIONS {
        let first_index = model.indices.len() as u32;
        for (i, branch) in branches.iter().enumerate() {
            if branch.radii[0] >= thinnest || i == 0 {
                let sides = match branch.radii[0] {
                    _ if i == 0 => sides,
                    r if r > 0.06 => sides.min(7),
                    r if r > 0.015 => sides.min(5),
                    _ => 3,
                };
                tube(model, branch, sides, thinnest, shape);
            }
        }
        lods.push(Lod {
            first_index,
            index_count: model.indices.len() as u32 - first_index,
            // A branch may vanish when it is thinner than a pixel.
            error: thinnest,
        });
    }
    let full = lods.remove(0);
    model.meshes.push(Mesh {
        hidden: false,
        node: 0,
        material: 0,
        first_index: full.first_index,
        index_count: full.index_count,
        first_vertex: 0,
        cast_shadows: true,
        distances: (0.0, f32::INFINITY),
        lods,
    });
}

fn tube(model: &mut ModelData, branch: &Branch, sides: usize, thinnest: f32, shape: &Shape) {
    let points = &branch.points;
    let last = points.len() - 1;
    let mut across = Vec3::X;
    let mut long = 0.0;
    // How often the texture goes around.
    let repeat = (branch.radii[0] * TAU / 0.6).round().max(1.0);
    // Far away, fewer rings are enough.
    let skip = if thinnest >= 0.02 { 2 } else { 1 };
    let mut before: Option<u32> = None;
    for i in (0..=last).filter(|i| i % skip == 0 || *i == last) {
        let (from, to) = (points[i.saturating_sub(1)], points[(i + 1).min(last)]);
        let axis = (to - from).normalize_or(Vec3::Y);
        across = across
            .reject_from(axis)
            .normalize_or(axis.any_orthonormal_vector());
        let other = axis.cross(across);
        if i > 0 {
            long += points[i].distance(points[i - 1]);
        }
        let ring = model.vertices.len() as u32;
        for side in 0..=sides {
            let part = side as f32 / sides as f32;
            let (sin, cos) = (part * TAU).sin_cos();
            let normal = across * cos + other * sin;
            let place = points[i] + normal * branch.radii[i];
            // Inside the crown, it is dark.
            let deep = (points[i].y / shape.height / 0.4).clamp(0.0, 1.0);
            model.vertices.push(Vertex {
                position: place,
                normal,
                uv: Vec2::new(part * repeat, -long / 0.6),
                tangent: other * cos - across * sin,
                sway: Sway {
                    amount: sway(shape, points[i]),
                    phase: branch.phase,
                    shade: (deep * 0.55 * 255.0) as u8,
                    unused: 0,
                },
            });
        }
        if let Some(before) = before {
            for side in 0..sides as u32 {
                let (a, b) = (before + side, ring + side);
                model.indices.extend([a, a + 1, b, b, a + 1, b + 1]);
            }
        }
        before = Some(ring);
    }
}
