//! What blocks and reflects light, simplified for rays.

use std::collections::BTreeMap;
use std::f32::consts::PI;
use std::sync::Arc;

use acvk_renderer::scene::{FoliageKind, Material, Mesh, ModelData, Surface};
use glam::{Affine3A, IVec2, Mat4, Vec2, Vec3, Vec4};

use super::bvh::{self, Bounds, Item, Tree, Triangle};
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
    /// Everything that is there once.
    world: Geometry,
    /// What stands at many places, such as trees. Each is kept once, in its own space, as a forest has too many leaves.
    parts: Vec<Geometry>,
    /// Which of `parts` is where.
    places: Vec<(u32, Mat4)>,
    paints: Vec<Paint>,
}

#[derive(Default)]
struct Geometry {
    triangles: Vec<Triangle>,
    /// For each triangle, by its tag.
    looks: Vec<Look>,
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
    world: Part,
    parts: Vec<Part>,
    places: Tree<Place>,
    paints: Vec<Paint>,
}

struct Part {
    tree: Tree,
    looks: Vec<Look>,
}

#[derive(Clone, Copy)]
struct Place {
    part: u32,
    /// Differs between all places.
    number: u32,
    to_part: Affine3A,
    bounds: Bounds,
}

impl Item for Place {
    fn bounds(&self) -> Bounds {
        self.bounds
    }

    fn middle(&self) -> Vec3 {
        (self.bounds.low + self.bounds.high) * 0.5
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub distance: f32,
    /// An index in `Solid::places`, or none for the world.
    place: Option<usize>,
    on: bvh::Hit,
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
        self.add_some(model, &small_textures(model), roots, |mesh| !mesh.hidden);
    }

    /// Only some of the meshes. `small` is from `small_textures`.
    pub fn add_some(
        &mut self,
        model: &ModelData,
        small: &[Option<Arc<Small>>],
        roots: &[Mat4],
        used: impl Fn(&Mesh) -> bool,
    ) {
        let first_paint = self.paints.len() as u32;
        let paints = model.materials.iter().map(|m| Paint::new(m, small));
        self.paints.extend(paints);
        let root = match roots {
            [] => return,
            [root] => *root,
            _ => Mat4::IDENTITY,
        };
        let mut nodes: Vec<Mat4> = Vec::with_capacity(model.nodes.len());
        for node in &model.nodes {
            let parent = node.parent.map_or(root, |parent| nodes[parent]);
            nodes.push(parent * node.transform);
        }
        if roots.len() == 1 {
            self.world.meshes(model, &nodes, first_paint, &used);
            (self.world).leaves(model, &nodes, first_paint, &mut self.paints);
            return;
        }
        let mut part = Geometry::default();
        part.meshes(model, &nodes, first_paint, &used);
        part.leaves(model, &nodes, first_paint, &mut self.paints);
        if !part.triangles.is_empty() {
            let number = self.parts.len() as u32;
            self.places.extend(roots.iter().map(|root| (number, *root)));
            self.parts.push(part);
        }
    }

    /// Of the things that are there once.
    pub fn triangles(&self) -> &[Triangle] {
        &self.world.triangles
    }

    /// Calls `found` for some points of each of the other things: the lowest and the highest one in each small square.
    pub fn outlines(&self, mut found: impl FnMut(Vec3)) {
        /// In metres.
        const SQUARE: f32 = 2.0;
        let outline = |part: &Geometry| -> Vec<Vec3> {
            let mut squares = BTreeMap::<[i32; 2], [Vec3; 2]>::new();
            for corner in part.triangles.iter().flat_map(Triangle::corners) {
                let square = Vec2::new(corner.x, corner.z) / SQUARE;
                let square: IVec2 = square.floor().as_ivec2();
                let [low, high] = squares.entry(square.to_array()).or_insert([corner; 2]);
                if corner.y < low.y {
                    *low = corner;
                }
                if corner.y > high.y {
                    *high = corner;
                }
            }
            squares.into_values().flatten().collect()
        };
        let outlines: Vec<_> = self.parts.iter().map(outline).collect();
        for (part, root) in &self.places {
            for point in &outlines[*part as usize] {
                found(root.transform_point3(*point));
            }
        }
    }

    /// The same for models that are the same, apart from their colours.
    pub fn digest(&self, digest: &mut super::Digest) {
        for part in std::iter::once(&self.world).chain(&self.parts) {
            for triangle in &part.triangles {
                let [a, b] = triangle.sides;
                for v in [triangle.corner, a, b] {
                    digest.add_vector(v);
                }
            }
            for look in &part.looks {
                digest.add(look.paint);
            }
        }
        for (part, root) in &self.places {
            digest.add(*part);
            for number in root.to_cols_array() {
                digest.add(number.to_bits());
            }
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
        let part = |geometry: Geometry| Part {
            tree: Tree::new(geometry.triangles),
            looks: geometry.looks,
        };
        let parts: Vec<_> = self.parts.into_iter().map(part).collect();
        let places = (0..).zip(self.places).filter_map(|(number, (part, root))| {
            let bounds = parts[part as usize].tree.bounds()?;
            let corners = bounds.corners().map(|corner| root.transform_point3(corner));
            Some(Place {
                part,
                number,
                to_part: Affine3A::from_mat4(root).inverse(),
                bounds: Bounds::of(corners),
            })
        });
        Solid {
            places: Tree::of(places.collect()),
            world: part(self.world),
            parts,
            paints: self.paints,
        }
    }
}

impl Geometry {
    fn meshes(
        &mut self,
        model: &ModelData,
        nodes: &[Mat4],
        first_paint: u32,
        used: impl Fn(&Mesh) -> bool,
    ) {
        for mesh in &model.meshes {
            let near = mesh.distances.0 <= DISTANCE && DISTANCE < mesh.distances.1;
            if !near || !used(mesh) || model.materials[mesh.material].surface == Surface::Blend {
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

    fn leaves(
        &mut self,
        model: &ModelData,
        nodes: &[Mat4],
        first_paint: u32,
        paints: &mut [Paint],
    ) {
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
            let first = paints[paint as usize].color.take();
            if let Some(texture) = first {
                // Of the whole texture, as the leaf's shape already leaves the rest out.
                let mean = texture.mean.truncate();
                paints[paint as usize].factor *= mean * foliage.tint;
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
}

impl Solid {
    fn part(&self, place: Option<usize>) -> &Part {
        place.map_or(&self.world, |place| {
            &self.parts[self.places.items[place].part as usize]
        })
    }

    fn look(&self, part: &Part, hit: &bvh::Hit) -> (&Paint, Vec2) {
        let look = &part.looks[part.tree.items[hit.triangle].tag as usize];
        let [a, b, c] = look.uv;
        let uv = a + (b - a) * hit.at[0] + (c - a) * hit.at[1];
        (&self.paints[look.paint as usize], uv)
    }

    fn look_of(&self, hit: &Hit) -> (&Paint, Vec2) {
        self.look(self.part(hit.place), &hit.on)
    }

    /// Whether a ray stops. Rays pass cut-outs by chance, as often as there are holes.
    fn stops(&self, part: &Part, hit: &bvh::Hit, ray: u32) -> bool {
        let (paint, uv) = self.look(part, hit);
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

    fn search(&self, from: Vec3, way: Vec3, most: f32, ray: u32, any: bool) -> Option<Hit> {
        let through = |part: &Part, from: Vec3, way: Vec3, most: f32, ray: u32| {
            let visit = |i: usize, most: f32| {
                let hit = part.tree.cross(i, from, way, most)?;
                (self.stops(part, &hit, ray)).then_some((hit.distance, hit))
            };
            part.tree.search(from, way, most, any, visit)
        };
        let mut found = through(&self.world, from, way, most, ray).map(|on| Hit {
            distance: on.distance,
            place: None,
            on,
        });
        if any && found.is_some() {
            return found;
        }
        let most = found.map_or(most, |hit| hit.distance);
        let closer = self.places.search(from, way, most, any, |i, most| {
            let place = &self.places.items[i];
            // The way is not made as long as 1 again, so distances stay the same.
            let from = place.to_part.transform_point3(from);
            let way = place.to_part.transform_vector3(way);
            // Trees of one kind must not let the same rays through.
            let ray = ray ^ (place.number + 1).wrapping_mul(0x9e37_79b9);
            let on = through(&self.parts[place.part as usize], from, way, most, ray)?;
            let hit = Hit {
                distance: on.distance,
                place: Some(i),
                on,
            };
            Some((on.distance, hit))
        });
        if closer.is_some() {
            found = closer;
        }
        found
    }

    /// `ray` is any number that differs between rays.
    pub fn hit(&self, from: Vec3, direction: Vec3, most: f32, ray: u32) -> Option<Hit> {
        self.search(from, direction, most, ray, false)
    }

    pub fn blocked(&self, from: Vec3, direction: Vec3, most: f32, ray: u32) -> bool {
        self.search(from, direction, most, ray, true).is_some()
    }

    /// The part of the light that the surface reflects.
    pub fn color(&self, hit: &Hit) -> Vec3 {
        let (paint, uv) = self.look_of(hit);
        let mut color = paint.color.as_ref().map_or(Vec4::ONE, |color| color.at(uv));
        if !paint.cut_out {
            color = (color.truncate() * paint.detail.lerp(Vec3::ONE, color.w)).extend(1.0);
        }
        (color.truncate() * paint.factor).clamp(Vec3::ZERO, Vec3::splat(0.9))
    }

    pub fn is_leaf(&self, hit: &Hit) -> bool {
        self.look_of(hit).0.leaf
    }

    /// Whether the ray saw the wrong side of a wall, so that it started inside of something.
    pub fn started_inside(&self, hit: &Hit) -> bool {
        let (paint, _) = self.look_of(hit);
        !hit.on.front && !paint.cut_out && !paint.leaf
    }

    /// Of the side that was hit, with length 1.
    pub fn normal(&self, hit: &Hit) -> Vec3 {
        let mut normal = self.part(hit.place).tree.items[hit.on.triangle].normal();
        if let Some(place) = hit.place {
            let to_part = self.places.items[place].to_part.matrix3;
            normal = (to_part.transpose() * glam::Vec3A::from(normal)).into();
        }
        let normal = normal.normalize_or(Vec3::Y);
        if hit.on.front { normal } else { -normal }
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

#[cfg(test)]
mod tests {
    use glam::Quat;

    use super::*;
    use crate::bake::track::tests::model;
    use crate::plants::Random;

    #[test]
    fn things_at_many_places_are_like_things_that_are_there_once() {
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        // Two walls that stand on the ground, and a smaller one across.
        let thing = model(&[
            (y, x, y, 0.2),
            (y + z, x * 0.5, y, 0.4),
            (y * 1.5 + x, z, y * 0.5, 0.6),
        ]);
        let ground = model(&[(Vec3::ZERO, x * 30., -z * 30., 0.3)]);
        let mut random = Random::new(3);
        let roots: Vec<_> = (0..40)
            .map(|i| {
                Mat4::from_scale_rotation_translation(
                    Vec3::new(1., 1.5, 0.8),
                    Quat::from_rotation_y(i as f32),
                    random.in_ball() * Vec3::new(20., 0., 20.),
                )
            })
            .collect();
        let mut shared = Builder::default();
        let mut copies = Builder::default();
        for builder in [&mut shared, &mut copies] {
            builder.add(&ground, &[Mat4::IDENTITY]);
        }
        shared.add(&thing, &roots);
        roots.iter().for_each(|root| copies.add(&thing, &[*root]));
        assert_eq!(shared.triangles().len(), 2);

        // No point is higher or lower, or further away.
        let bounds = Bounds::of(copies.triangles()[2..].iter().flat_map(Triangle::corners));
        let mut outline = Vec::new();
        shared.outlines(|point| outline.push(point));
        let found = Bounds::of(outline);
        assert!((bounds.low.y - found.low.y).abs() < 1e-4);
        assert!((bounds.high.y - found.high.y).abs() < 1e-4);
        assert!(found.low.x >= bounds.low.x - 1e-3 && found.high.x <= bounds.high.x + 1e-3);

        let (shared, copies) = (shared.build(), copies.build());
        let mut hits = 0;
        for i in 0..5000 {
            let from = random.in_ball() * 20. + y;
            let way = random.in_ball().normalize();
            let [a, b] = [&shared, &copies].map(|solid| {
                let hit = solid.hit(from, way, 50., i)?;
                Some((
                    hit.distance,
                    solid.normal(&hit),
                    solid.color(&hit),
                    solid.started_inside(&hit),
                ))
            });
            assert_eq!(a.is_some(), b.is_some());
            assert_eq!(a.is_some(), shared.blocked(from, way, 50., i));
            if let (Some(a), Some(b)) = (a, b) {
                assert!((a.0 - b.0).abs() < 1e-3, "{a:?} {b:?}");
                assert!((a.1 - b.1).length() < 1e-3, "{a:?} {b:?}");
                assert_eq!((a.2, a.3), (b.2, b.3));
                hits += usize::from(a.1.y.abs() < 0.5);
            }
        }
        assert!(hits > 100, "{hits}");
    }
}
