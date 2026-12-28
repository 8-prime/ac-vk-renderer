//! Takes the pictures of plants that are drawn in their place when they are far away, see `Impostor` in scene.rs. It runs
//! on the CPU while a track loads, as it needs no more than a moment there and is the same on all graphics cards.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use acvk_renderer::ash::vk::Format;
use acvk_renderer::scene::{
    Foliage, FoliageKind, Impostor, Leaf, Material, ModelData, Node, Seed, Surface, Texture,
};
use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::bake::texels::Small;
use crate::bake::{Digest, cache};

/// Points for each texel, side by side.
const FINER: usize = 2;
const PICTURES: usize = (Impostor::GRID * Impostor::GRID) as usize;
const LEVELS: usize = Impostor::LEVELS as usize;

/// Texels to each side of a picture of a tree, and of a plant of the undergrowth.
const TREE: usize = 512;
const LOW: usize = 128;
/// `Foliage::stand_in` for plants whose pictures have `LOW` texels, for each metre of their height.
pub(crate) const LOW_STAND_IN: f32 = 2.0;
/// Plants are culled in squares of this size, in metres.
const CELL: f32 = 60.0;

/// Where a plant stands whose pictures are known.
pub(crate) struct Place {
    pub root: Vec3,
    pub height: f32,
    pub turned: f32,
    /// Which of the plants.
    pub plant: usize,
}

/// Models of plants, their heights, and where they stand.
#[derive(Default)]
pub(crate) struct Impostors {
    data: ModelData<'static>,
    sizes: Vec<Vec2>,
    /// `Foliage::stand_in` for a plant of 1 m.
    stand_ins: Vec<f32>,
    places: Vec<Place>,
}

impl Impostors {
    fn show(&mut self, plant: &Plant, texels: usize, mut material: Material) -> usize {
        let Pictures {
            color,
            shape,
            open,
            size,
        } = pictures_of(plant, texels);
        material.color = 1.0;
        material.diffuse_map = Some(self.data.textures.len());
        material.normal_map = Some(self.data.textures.len() + 1);
        material.shine_map = Some(self.data.textures.len() + 2);
        material.surface = Surface::AlphaTest;
        self.data.textures.extend([color, shape, open]);
        self.data.materials.push(material);
        self.sizes.push(size);
        self.stand_ins
            .push(if texels == LOW { LOW_STAND_IN } else { 1.0 });
        self.sizes.len() - 1
    }

    /// Takes pictures of a model that stands at the origin and is `height` high. Returns its number.
    pub fn show_model(&mut self, model: &ModelData, height: f32) -> usize {
        // The leaves are most of what there is to be seen.
        let material = model.foliage.first().map_or(0, |foliage| foliage.material);
        let plant = Plant::of_model(model, height);
        self.show(&plant, TREE, model.materials[material])
    }

    /// The plants of a model that are drawn as `FoliageKind::Trees`, if their pictures are to take over.
    pub fn add_low(&mut self, model: &ModelData) {
        let mut known = HashMap::new();
        for foliage in model.foliage.iter().filter(|f| f.stand_in == LOW_STAND_IN) {
            let FoliageKind::Trees { seeds, leaves } = &foliage.kind else {
                continue;
            };
            for seed in &model.seeds[seeds.start as usize..seeds.end as usize] {
                let plant = *known.entry(seed.source).or_insert_with(|| {
                    let leaves = seed.source..seed.source + leaves;
                    let plant = Plant::of_leaves(model, foliage, leaves);
                    self.show(&plant, LOW, model.materials[foliage.material])
                });
                self.places.push(Place {
                    root: seed.position,
                    height: seed.height,
                    turned: seed.turned,
                    plant,
                });
            }
        }
    }

    pub fn place(&mut self, place: Place) {
        self.places.push(place);
    }

    /// A model in the world's space with all of them.
    pub fn model(self) -> ModelData<'static> {
        let mut data = self.data;
        data.nodes.push(Node {
            name: "impostors".into(),
            parent: None,
            transform: Mat4::IDENTITY,
        });
        let crowding = crowding(&self.places);
        let mut cells = BTreeMap::<_, Vec<usize>>::new();
        for (i, place) in self.places.iter().enumerate() {
            let cell = (place.root / CELL).floor().as_ivec3();
            cells.entry((cell.x, cell.z)).or_default().push(i);
        }
        for members in cells.into_values() {
            let first = data.seeds.len() as u32;
            let mut corners = (Vec3::MAX, Vec3::MIN);
            for i in members {
                let place = &self.places[i];
                let size = self.sizes[place.plant] * place.height;
                // It may be seen from above, and the wind moves it.
                let around = Vec3::new(size.x, 0.0, size.x) + size.y * 0.2;
                corners.0 = corners.0.min(place.root - around);
                let top = around.with_y(2.2 * size.y);
                corners.1 = corners.1.max(place.root + top);
                data.seeds.push(Seed {
                    position: place.root,
                    height: place.height,
                    normal: Vec3::new(self.stand_ins[place.plant], crowding[i], 0.0),
                    turned: place.turned,
                    uv: self.sizes[place.plant],
                    source: place.plant as u32,
                    unused: 0,
                });
            }
            data.foliage.push(Foliage {
                node: 0,
                material: 0,
                kind: FoliageKind::Impostors {
                    seeds: first..data.seeds.len() as u32,
                },
                corners,
                size: 1.0,
                width: 1.0,
                pictures: (1, 1),
                tint: Vec3::ONE,
                cast_shadows: true,
                stand_in: 0.0,
            });
        }
        data
    }
}

/// How much of the light from the sides others take from each plant, from 0 to 1.
fn crowding(places: &[Place]) -> Vec<f32> {
    /// Up to so many times its height away.
    const NEAR: f32 = 1.0;
    let cell = |place: Vec3| {
        (
            (place.x / 16.0).floor() as i32,
            (place.z / 16.0).floor() as i32,
        )
    };
    // Low plants do not count.
    let mut cells = HashMap::<_, Vec<&Place>>::new();
    for place in places.iter().filter(|place| place.height > 3.0) {
        cells.entry(cell(place.root)).or_default().push(place);
    }
    let one = |place: &Place| {
        let (x, z) = cell(place.root);
        let around = (x - 1..=x + 1).flat_map(|x| (z - 1..=z + 1).map(move |z| (x, z)));
        let mut sides = [0.0_f32; 8];
        for other in around.filter_map(|cell| cells.get(&cell)).flatten() {
            let way = other.root - place.root;
            let far = Vec2::new(way.x, way.z).length();
            let high = other.height + way.y;
            if far > 0.1 && far < high * NEAR {
                let side = (way.z.atan2(way.x) / std::f32::consts::TAU + 0.5) * 8.0;
                let hides = (high / place.height.max(3.0)).min(1.0) * (1.0 - far / (high * NEAR));
                let side = &mut sides[side as usize % 8];
                *side = side.max((hides * 1.6).min(1.0));
            }
        }
        sides.iter().sum::<f32>() / 8.0
    };
    places.iter().map(one).collect()
}

/// Pictures of a plant that is 1 m high and stands at the origin.
struct Pictures {
    color: Texture<'static>,
    shape: Texture<'static>,
    /// See `sun`.
    open: Texture<'static>,
    /// Its radius, and half of its height.
    size: Vec2,
}

/// A plant that is 1 m high and stands at the origin, as triangles.
#[derive(Default)]
struct Plant {
    triangles: Vec<Triangle>,
}

struct Triangle {
    corners: [Vec3; 3],
    normal: Vec3,
    /// In linear light.
    color: Vec3,
    /// Of its surroundings, which the rest of the plant hides.
    shade: f32,
    /// Leaves look the same from both sides.
    leaf: bool,
}

/// A leaf is a diamond with the area of the one in foliage.vert, as its corners are smaller than a texel anyway.
const LEAF: [Vec2; 4] = [
    Vec2::new(0.0, -0.04),
    Vec2::new(-1.09, 0.45),
    Vec2::new(1.09, 0.45),
    Vec2::new(0.0, 1.04),
];
const LEAF_TRIANGLES: [[usize; 3]; 2] = [[0, 2, 3], [0, 3, 1]];

/// The colours of a material, in linear light.
struct Paint {
    map: Option<Small>,
    factor: Vec3,
}

impl Paint {
    fn new(model: &ModelData, material: usize, tint: Vec3) -> Self {
        let material = &model.materials[material];
        let map = material.diffuse_map;
        Self {
            map: map.and_then(|map| Small::new(&model.textures[map])),
            factor: tint * material.color,
        }
    }

    fn at(&self, uv: Vec2) -> Vec3 {
        let color = self.map.as_ref().map(|map| map.at(uv).truncate());
        color.unwrap_or(Vec3::ONE) * self.factor
    }
}

impl Plant {
    /// All of a model that stands at the origin and is `height` high.
    fn of_model(model: &ModelData, height: f32) -> Self {
        let mut plant = Self::default();
        for mesh in &model.meshes {
            let paint = Paint::new(model, mesh.material, Vec3::ONE);
            // Thinner branches are less than a texel.
            let lod = mesh.lods.iter().rev().find(|lod| lod.error <= 0.01);
            let (first, count) = lod.map_or((mesh.first_index, mesh.index_count), |lod| {
                (lod.first_index, lod.index_count)
            });
            let indices = &model.indices[first as usize..(first + count) as usize];
            for triangle in indices.as_chunks::<3>().0 {
                let corners = triangle.map(|i| &model.vertices[(mesh.first_vertex + i) as usize]);
                let uv = corners.iter().map(|v| v.uv).sum::<Vec2>() / 3.0;
                let normal: Vec3 = corners.iter().map(|v| v.normal).sum();
                plant.triangles.push(Triangle {
                    corners: corners.map(|v| v.position / height),
                    normal: normal.normalize_or(Vec3::Y),
                    color: paint.at(uv),
                    shade: f32::from(corners[0].sway.shade) / 255.0,
                    leaf: false,
                });
            }
        }
        for foliage in &model.foliage {
            if let FoliageKind::Leaves(range) = &foliage.kind {
                plant.leaves(model, foliage, range.clone(), 1.0 / height);
            }
        }
        plant
    }

    /// One of the plants that `FoliageKind::Trees` places.
    fn of_leaves(model: &ModelData, foliage: &Foliage, leaves: Range<u32>) -> Self {
        let mut plant = Self::default();
        plant.leaves(model, foliage, leaves, 1.0);
        plant
    }

    fn leaves(&mut self, model: &ModelData, foliage: &Foliage, leaves: Range<u32>, scale: f32) {
        let paint = Paint::new(model, foliage.material, foliage.tint);
        let pictures = Vec2::new(foliage.pictures.0 as f32, foliage.pictures.1 as f32);
        for leaf in &model.leaves[leaves.start as usize..leaves.end as usize] {
            self.leaf(leaf, foliage.width, pictures, scale, &paint);
        }
    }

    fn leaf(&mut self, leaf: &Leaf, width: f32, pictures: Vec2, scale: f32, paint: &Paint) {
        let reach = leaf.along.length();
        let along = leaf.along / reach.max(1e-6);
        let side = along.cross(leaf.up);
        let half_width = 0.5 * width * reach;
        let cell = Vec2::new(
            (leaf.picture % pictures.x as u32) as f32,
            (leaf.picture / pictures.x as u32) as f32,
        );
        // No two leaves have the same colour, as in foliage.vert.
        let number = self.triangles.len() as u32 / LEAF_TRIANGLES.len() as u32;
        let bright = 0.8 + 0.4 * crate::plants::Random::new(number).next();
        let corner = |shape: Vec2| {
            let at = leaf.position
                + along * (shape.y * reach)
                + side * (shape.x * half_width)
                + leaf.up * (shape.x.abs() * leaf.fold * half_width);
            at * scale
        };
        for triangle in LEAF_TRIANGLES {
            let shapes = triangle.map(|i| LEAF[i]);
            let middle = shapes.iter().sum::<Vec2>() / 3.0;
            let uv = Vec2::new(0.5 + 0.36 * middle.x, 0.92 - 0.84 * middle.y);
            self.triangles.push(Triangle {
                corners: shapes.map(corner),
                normal: leaf.up,
                color: paint.at((cell + uv) / pictures) * bright,
                shade: f32::from(leaf.sway.shade) / 255.0,
                leaf: true,
            });
        }
    }

    /// Its radius, and half of its height.
    fn size(&self) -> Vec2 {
        let corners = self.triangles.iter().flat_map(|t| t.corners);
        let most = corners.fold(Vec2::ZERO, |most, at| {
            most.max(Vec2::new(at.with_y(0.0).length(), at.y / 2.0))
        });
        most.max(Vec2::splat(0.01))
    }
}

/// A plant as seen from infinitely far away.
struct Look {
    /// To the eye, to the right and up.
    axes: [Vec3; 3],
    /// Half of what is seen.
    extent: Vec2,
    middle: Vec3,
    /// To each side.
    points: usize,
    /// For each point: how far in front of the middle the plant is, and the number of the triangle there.
    nearest: Vec<(f32, u32)>,
}

impl Look {
    fn new(plant: &Plant, axes: [Vec3; 3], extent: Vec2, middle: Vec3, points: usize) -> Self {
        let mut look = Self {
            axes,
            extent,
            middle,
            points,
            nearest: vec![(f32::MIN, u32::MAX); points * points],
        };
        for (number, triangle) in plant.triangles.iter().enumerate() {
            if triangle.leaf || triangle.normal.dot(axes[0]) > -0.3 {
                look.draw(triangle.corners, number as u32);
            }
        }
        look
    }

    /// In points, and how far in front of the middle.
    fn place(&self, at: Vec3) -> Vec3 {
        let at = at - self.middle;
        let [to_eye, right, up] = self.axes;
        let place = Vec2::new(at.dot(right), -at.dot(up)) / self.extent * 0.5 + 0.5;
        (place * self.points as f32).extend(at.dot(to_eye))
    }

    /// The other way around.
    fn at(&self, place: Vec3) -> Vec3 {
        let [to_eye, right, up] = self.axes;
        let flat = (place.truncate() / self.points as f32 * 2.0 - 1.0) * self.extent;
        self.middle + right * flat.x - up * flat.y + to_eye * place.z
    }

    fn draw(&mut self, corners: [Vec3; 3], number: u32) {
        let [a, b, c] = corners.map(|corner| self.place(corner));
        let area = (b - a).truncate().perp_dot((c - a).truncate());
        if area.abs() < 1e-9 {
            return;
        }
        let points = self.points as f32;
        let (low, high) = (a.min(b).min(c), a.max(b).max(c));
        // Points are in the middle of their squares.
        let first = |x: f32| (x - 0.5).ceil().max(0.0) as usize;
        let end = |x: f32| ((x - 0.5).floor() + 1.0).clamp(0.0, points) as usize;
        for y in first(low.y)..end(high.y) {
            for x in first(low.x)..end(high.x) {
                let at = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                let part = |from: Vec3, to: Vec3| {
                    (to.truncate() - from.truncate()).perp_dot(at - from.truncate()) / area
                };
                let (of_c, of_a, of_b) = (part(a, b), part(b, c), part(c, a));
                if of_a < 0.0 || of_b < 0.0 || of_c < 0.0 {
                    continue;
                }
                let depth = a.z * of_a + b.z * of_b + c.z * of_c;
                let place = &mut self.nearest[y * self.points + x];
                if depth > place.0 {
                    *place = (depth, number);
                }
            }
        }
    }
}

/// Where the sun may stand. The pictures say how much of it each point sees from `Sun::KEPT` alone.
struct Sun {
    /// The plant as the sun sees it, for each place of it, and only the depths of that.
    looks: Vec<(Look, Vec<f32>)>,
    /// For each place of the sun, how much it counts for each of `KEPT`.
    weights: Vec<Vec4>,
    /// Closer to each other than this, points do not shade each other.
    near: f32,
}

impl Sun {
    /// To each side of what the sun sees.
    const POINTS: usize = 384;
    /// How high above the horizon the last three of `KEPT` are. impostor.vert has the same number.
    const LOW: f32 = 0.35;

    /// Up, and to the sides.
    fn kept() -> [Vec3; 4] {
        std::array::from_fn(|i| match i {
            0 => Vec3::Y,
            i => direction((i - 1) as f32 / 3.0, Self::LOW),
        })
    }

    fn new(plant: &Plant, size: Vec2) -> Self {
        let rows = [(0.12, 7), (0.45, 7), (0.8, 6), (1.2, 3)];
        let ways = rows.into_iter().flat_map(|(rise, count)| {
            (0..count).map(move |i| direction((i as f32 + rise) / count as f32, rise))
        });
        let ways: Vec<Vec3> = ways.collect();
        let radius = size.length() * 1.02;
        let looks = crate::bake::parallel(ways.len(), 1, |range| {
            let way = ways[range.start];
            let right = Vec3::Y.cross(way).normalize();
            let axes = [way, right, way.cross(right)];
            let middle = Vec3::Y * size.y;
            let mut look = Look::new(plant, axes, Vec2::splat(radius), middle, Self::POINTS);
            // Millions of points ask for them, so they should be close together in memory.
            let depths = std::mem::take(&mut look.nearest);
            (look, depths.into_iter().map(|(depth, _)| depth).collect())
        });
        // The linear function of the direction that fits best, by least squares, and its values for `KEPT`.
        let sum = ways.iter().map(|way| way.extend(1.0));
        let sum = sum.map(|w| Mat4::from_cols(w * w.x, w * w.y, w * w.z, w));
        let inverse = sum.fold(Mat4::ZERO, |a, b| a + b).inverse();
        let kept = Self::kept();
        let weights = ways.iter().map(|way| {
            let fit = inverse * way.extend(1.0);
            Vec4::from_array(kept.map(|kept| kept.extend(1.0).dot(fit)))
        });
        Self {
            looks,
            weights: weights.collect(),
            near: 3.0 * radius / Self::POINTS as f32,
        }
    }

    /// How much of the sun reaches a point from each of `KEPT`. May be less than 0 or more than 1.
    fn at(&self, point: Vec3, normal: Vec3) -> Vec4 {
        let looks = self.looks.iter().zip(&self.weights);
        let free = looks.filter(|((look, depths), _)| {
            let place = look.place(point);
            let clamped = |x: f32| (x.max(0.0) as usize).min(Self::POINTS - 1);
            let nearest = depths[clamped(place.y) * Self::POINTS + clamped(place.x)];
            // A leaf that the light grazes is not in its own shade: within one point, its depth changes a lot.
            let cosine = look.axes[0].dot(normal).abs().max(0.1);
            nearest <= place.z + self.near * (0.5 + 0.5 / cosine)
        });
        free.map(|(_, weight)| *weight).sum()
    }
}

/// `turn` is from 0 to 1, starting at +z and then towards +x. `rise` is in radians.
fn direction(turn: f32, rise: f32) -> Vec3 {
    let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
    Vec3::new(sin * rise.cos(), rise.sin(), cos * rise.cos())
}

/// A picture with colours in linear light, their share of each texel in w, and the others as numbers from 0 to 1.
#[derive(Clone)]
struct Taken {
    color: Vec<Vec4>,
    shape: Vec<Vec4>,
    open: Vec<Vec4>,
}

/// Draws a plant as seen from one side, with `texels` to each side.
fn take(plant: &Plant, sun: &Sun, size: Vec2, picture: u32, texels: usize) -> Taken {
    let axes = Impostor::axes(picture);
    let [to_eye, right, up] = axes;
    let extent = Impostor::extent(picture, size) / (1.0 - 2.0 * Impostor::MARGIN);
    let look = Look::new(plant, axes, extent, Vec3::Y * size.y, texels * FINER);
    let mut taken = Taken {
        color: Vec::with_capacity(texels * texels),
        shape: Vec::with_capacity(texels * texels),
        open: Vec::with_capacity(texels * texels),
    };
    for y in 0..texels {
        for x in 0..texels {
            let (mut color, mut count, mut suns) = (Vec3::ZERO, 0.0, 0.0);
            let (mut shape, mut open, mut facing) = (Vec4::ZERO, Vec4::ZERO, Vec3::Z);
            for i in 0..FINER * FINER {
                let (x, y) = (x * FINER + i % FINER, y * FINER + i / FINER);
                let (depth, number) = look.nearest[y * look.points + x];
                let Some(triangle) = plant.triangles.get(number as usize) else {
                    continue;
                };
                let normal = triangle.normal;
                let back = triangle.leaf && normal.dot(to_eye) < 0.0;
                let normal = if back { -normal } else { normal };
                color += triangle.color;
                shape += Vec4::new(0.0, 0.0, triangle.shade, depth / size.length() * 0.5 + 0.5);
                // The mean of leaves that face all ways would face the eye, like none of them.
                if count == 0.0 {
                    facing = normal;
                }
                count += 1.0;
                // Takes the longest. Two of the four points are enough.
                if suns < 2.0 {
                    open += sun.at(
                        look.at(Vec3::new(x as f32 + 0.5, y as f32 + 0.5, depth)),
                        triangle.normal,
                    );
                    suns += 1.0;
                }
            }
            let part = 1.0 / f32::max(count, 1.0);
            let covered = count / (FINER * FINER) as f32;
            taken.color.push((color * part).extend(covered));
            let flat = Vec2::new(facing.dot(right), facing.dot(up)) * 0.5 + 0.5;
            let shape = shape * part;
            taken.shape.push(flat.extend(shape.z).extend(shape.w));
            taken.open.push(open / f32::max(suns, 1.0));
        }
    }
    taken
}

/// The next smaller level. What covers nothing does not count.
fn halved(taken: &Taken, texels: usize) -> Taken {
    let half = texels / 2;
    let four = |i: usize| {
        let (x, y) = (i % half * 2, i / half * 2);
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| (y + b) * texels + x + a)
    };
    let mean = |i: usize| {
        let all: f32 = four(i).iter().map(|t| taken.color[*t].w).sum();
        let mix = |from: &[Vec4]| {
            let sum: Vec4 = four(i).iter().map(|t| from[*t] * taken.color[*t].w).sum();
            sum / all.max(1e-6)
        };
        let color = mix(&taken.color).truncate().extend(all / 4.0);
        // As in `take`, one of them.
        let from = i.wrapping_mul(0x9e37_79b1) >> 16;
        let mut some = (0..4).map(|t| four(i)[(from + t) % 4]);
        let one = some.find(|t| taken.color[*t].w > 0.4);
        let one = one.unwrap_or(four(i)[0]);
        let flat = taken.shape[one].truncate().truncate();
        let shape = mix(&taken.shape);
        (
            color,
            (flat.extend(shape.z).extend(shape.w), mix(&taken.open)),
        )
    };
    let (color, (shape, open)) = (0..half * half).map(mean).unzip();
    Taken { color, shape, open }
}

/// Gives texels that cover nothing the look of those around them, as filters read them too.
fn filled(mut taken: Taken, texels: usize) -> Taken {
    let parts: Vec<f32> = taken.color.iter().map(|c| c.w).collect();
    let all = parts.iter().sum::<f32>().max(1e-6);
    let mean = |of: &[Vec4]| {
        of.iter()
            .zip(&parts)
            .map(|(x, part)| x * part)
            .sum::<Vec4>()
            / all
    };
    let (color, shape, open) = (mean(&taken.color), mean(&taken.shape), mean(&taken.open));
    for i in (0..texels * texels).filter(|i| parts[*i] <= 0.0) {
        let (x, y) = (i % texels, i / texels);
        let mut around = (y.saturating_sub(1)..(y + 2).min(texels))
            .flat_map(|y| (x.saturating_sub(1)..(x + 2).min(texels)).map(move |x| y * texels + x));
        let next = around.find(|j| parts[*j] > 0.0);
        taken.color[i] = next.map_or(color, |j| taken.color[j]).with_w(0.0);
        taken.shape[i] = next.map_or(shape, |j| taken.shape[j]);
        taken.open[i] = next.map_or(open, |j| taken.open[j]);
    }
    smooth_depth(&mut taken.shape, &parts, texels);
    taken
}

/// The depth of pictures of this size says how far whole branches are in front of the plant's middle. impostor.glsl moves all
/// that one sees by it, so it must not jump: where there is little, what is around it counts more.
fn smooth_depth(shape: &mut [Vec4], parts: &[f32], texels: usize) {
    /// Matches `CLUMPS` in impostor.glsl.
    const CLUMPS: usize = 16;
    /// In texels.
    const AROUND: f32 = 1.0;
    if texels != CLUMPS {
        return;
    }
    let place = |i: usize| Vec2::new((i % texels) as f32, (i / texels) as f32);
    let depths: Vec<f32> = shape.iter().map(|shape| shape.w).collect();
    for (i, shape) in shape.iter_mut().enumerate() {
        let (mut sum, mut all) = (0.0, 0.0);
        for (j, (depth, part)) in depths.iter().zip(parts).enumerate() {
            let far = place(i).distance(place(j)) / AROUND;
            let weight = part * (-0.5 * far * far).exp().max(1e-9);
            sum += depth * weight;
            all += weight;
        }
        if all > 0.0 {
            shape.w = sum / all;
        }
    }
}

/// Changes when the pictures of the same plant do.
const VERSION: u32 = 8;

/// The pictures of a plant, with `texels` to each side of a picture, a power of two. Keeps them in a file, as they depend on
/// nothing but the plant, which many tracks have.
fn pictures_of(plant: &Plant, texels: usize) -> Pictures {
    let mut digest = Digest::new();
    for triangle in &plant.triangles {
        for corner in triangle.corners {
            digest.add_vector(corner);
        }
        digest.add_vector(triangle.color);
        digest.add(triangle.shade.to_bits());
    }
    // So that other pictures of the same plant take the place of the old file, which had 256 texels for trees.
    let mut name = Digest(digest.0);
    name.add(texels.min(256) as u32);
    let name = format!("plant-{:016x}", name.0);
    digest.add(texels as u32);
    digest.add(VERSION);
    let size = plant.size();
    let side = texels * Impostor::GRID as usize;
    let length = |level: usize| (side >> level) * (side >> level);
    let known = cache::load(&name, &digest);
    let known =
        known.filter(|all| all.len() == 3 * (0..LEVELS).map(length).sum::<usize>() - length(0));
    let all = known.unwrap_or_else(|| {
        let all = take_all(plant, size, texels);
        // It only takes longer the next time.
        let _ = cache::store(&name, &digest, &all);
        all
    });
    let mut rest = &all[..];
    let mut texture = |color, finest: usize| Texture {
        format: Format::BC3_UNORM_BLOCK,
        color,
        width: (side >> finest) as u32,
        height: (side >> finest) as u32,
        levels: (finest..LEVELS)
            .map(|level| {
                rest.split_off(..length(level))
                    .unwrap_or_default()
                    .to_vec()
                    .into()
            })
            .collect(),
    };
    Pictures {
        color: texture(true, 0),
        shape: texture(false, 0),
        // Changes little from leaf to leaf.
        open: texture(false, 1),
        size,
    }
}

/// All levels of the three textures, one after the other.
fn take_all(plant: &Plant, size: Vec2, texels: usize) -> Vec<u8> {
    let sun = Sun::new(plant, size);
    let taken = crate::bake::parallel(PICTURES, 1, |range| {
        let mut now = take(plant, &sun, size, range.start as u32, texels);
        let mut side = texels;
        let mut all = Vec::new();
        for level in 0..LEVELS {
            if level > 0 {
                now = halved(&now, side);
                side /= 2;
            }
            let full = filled(now.clone(), side);
            let color = full.color.iter().map(|c| {
                let [r, g, b] = c.truncate().to_array().map(encoded);
                [r, g, b, byte(c.w)]
            });
            let bytes = |of: &[Vec4]| {
                of.iter()
                    .map(|s| s.to_array().map(byte))
                    .collect::<Vec<_>>()
            };
            all.push([
                compressed(&color.collect::<Vec<_>>(), side),
                compressed(&bytes(&full.shape), side),
                compressed(&bytes(&full.open), side),
            ]);
        }
        all
    });
    let mut data = Vec::new();
    let finest = |texture| usize::from(texture == 2);
    for (texture, level) in (0..3).flat_map(|t| (finest(t)..LEVELS).map(move |level| (t, level))) {
        // Rows of blocks of the pictures that are side by side.
        let row = (texels >> level) / 4 * 16;
        for pictures in taken.chunks(Impostor::GRID as usize) {
            for y in 0..row / 16 {
                for picture in pictures {
                    data.extend_from_slice(&picture[level][texture][y * row..][..row]);
                }
            }
        }
    }
    data
}

fn byte(x: f32) -> u8 {
    (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// As sRGB.
fn encoded(x: f32) -> u8 {
    byte(if x <= 0.003_130_8 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    })
}

/// As BC3: blocks of 4x4 texels, each with two values for alpha and two colours, and which mix of them each texel has.
fn compressed(texels: &[[u8; 4]], side: usize) -> Vec<u8> {
    let mut data = Vec::with_capacity(side * side);
    for y in (0..side).step_by(4) {
        for x in (0..side).step_by(4) {
            let block: [[u8; 4]; 16] =
                std::array::from_fn(|i| texels[(y + i / 4) * side + x + i % 4]);
            data.extend(alpha_block(&block));
            data.extend(color_block(&block));
        }
    }
    data
}

fn alpha_block(block: &[[u8; 4]; 16]) -> [u8; 8] {
    let alphas = block.map(|texel| texel[3]);
    let high = alphas.into_iter().max().unwrap_or(0);
    let low = alphas.into_iter().min().unwrap_or(0);
    let mut bits = 0_u64;
    if high > low {
        let span = u32::from(high - low);
        for (i, alpha) in alphas.into_iter().enumerate() {
            // From the low end to the high one in 7 steps. The ends have the numbers 1 and 0, and between them it goes
            // from 7 down to 2.
            let step = (u32::from(alpha - low) * 14 + span) / (2 * span);
            let index = match step {
                0 => 1,
                7 => 0,
                step => 8 - step,
            };
            bits |= u64::from(index) << (3 * i);
        }
    }
    let mut data = [0; 8];
    data[0] = high;
    data[1] = low;
    data[2..].copy_from_slice(&bits.to_le_bytes()[..6]);
    data
}

fn color_block(block: &[[u8; 4]; 16]) -> [u8; 8] {
    let colors = block.map(|[r, g, b, _]| Vec3::new(r.into(), g.into(), b.into()));
    let mean = colors.iter().sum::<Vec3>() / 16.0;
    // Along the direction in which the colours differ the most. A few steps are enough to find it.
    let mut axis = Vec3::ONE;
    for _ in 0..4 {
        let sum: Vec3 = colors
            .iter()
            .map(|c| (*c - mean) * (*c - mean).dot(axis))
            .sum();
        axis = sum.normalize_or(Vec3::ONE.normalize());
    }
    let along = colors.map(|c| (c - mean).dot(axis));
    let (low, high) = along
        .iter()
        .fold((f32::MAX, f32::MIN), |(l, h), x| (l.min(*x), h.max(*x)));
    let pack = |c: Vec3| {
        let part = |x: f32, most: f32| (x.clamp(0.0, 255.0) / 255.0 * most + 0.5) as u16;
        part(c.x, 31.0) << 11 | part(c.y, 63.0) << 5 | part(c.z, 31.0)
    };
    let unpack = |c: u16| {
        let part = |x: u16, most: f32| f32::from(x) / most * 255.0;
        Vec3::new(
            part(c >> 11, 31.0),
            part(c >> 5 & 63, 63.0),
            part(c & 31, 31.0),
        )
    };
    let ends = [pack(mean + axis * high), pack(mean + axis * low)];
    let [a, b] = ends.map(unpack);
    let palette = [a, b, (a * 2.0 + b) / 3.0, (a + b * 2.0) / 3.0];
    let mut bits = 0_u32;
    for (i, color) in colors.iter().enumerate() {
        let far = |j: &usize| palette[*j].distance_squared(*color);
        let best = (0..4).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(0);
        bits |= (best as u32) << (2 * i);
    }
    let mut data = [0; 8];
    data[..2].copy_from_slice(&ends[0].to_le_bytes());
    data[2..4].copy_from_slice(&ends[1].to_le_bytes());
    data[4..].copy_from_slice(&bits.to_le_bytes());
    data
}

#[cfg(test)]
mod tests {
    use acvk_renderer::scene::Sway;

    use super::*;

    /// Leaves in a ball that stands on the ground, 1 m high. Those at +x are red, those at +z blue.
    fn ball() -> Plant {
        let mut random = crate::plants::Random::new(3);
        let mut plant = Plant::default();
        for _ in 0..20_000 {
            let place = random.in_ball();
            let color = Vec3::new(f32::from(place.x > 0.7), 0.5, f32::from(place.z > 0.7));
            let leaf = Leaf {
                position: place * 0.45 + Vec3::Y * 0.5,
                picture: 0,
                along: random.in_ball().normalize() * 0.03,
                sway: Sway::default(),
                up: Vec3::Y,
                fold: 0.0,
            };
            let paint = Paint {
                map: None,
                factor: color,
            };
            plant.leaf(&leaf, 0.8, Vec2::ONE, 1.0, &paint);
        }
        plant
    }

    /// The mean colour of a part of a picture around a place from -1 to 1, up and to the right.
    fn seen(taken: &Taken, texels: usize, place: Vec2) -> Vec4 {
        let middle = (place * Vec2::new(0.5, -0.5) + 0.5) * texels as f32;
        let range = |x: f32| (x - 3.0) as usize..(x + 3.0) as usize;
        let around = range(middle.y).flat_map(|y| range(middle.x).map(move |x| y * texels + x));
        around.map(|i| taken.color[i]).sum::<Vec4>() / 36.0
    }

    #[test]
    fn pictures_show_the_plant_from_all_sides() {
        let plant = ball();
        let size = plant.size();
        assert!((size - 0.48).abs().max_element() < 0.05, "{size}");
        let sun = Sun::new(&plant, size);
        let quarter = Impostor::AROUND / 4;
        let [from_z, from_x] = [0, quarter].map(|picture| take(&plant, &sun, size, picture, 64));
        // From +z, +x is at the right. From +x, +z is at the left.
        let right = seen(&from_z, 64, Vec2::new(0.8, 0.0));
        let front = seen(&from_z, 64, Vec2::ZERO);
        assert!(right.x > 0.4 && right.z < 0.1, "{right}");
        assert!(front.z > 0.5 && front.x < 0.1 && front.w > 0.9, "{front}");
        let left = seen(&from_x, 64, Vec2::new(-0.8, 0.0));
        let front = seen(&from_x, 64, Vec2::ZERO);
        assert!(left.z > 0.4 && left.x < 0.1, "{left}");
        assert!(front.x > 0.5 && front.z < 0.1, "{front}");
        // Nothing is where the plant is not.
        assert_eq!(seen(&from_z, 64, Vec2::new(0.85, 0.85)).w, 0.0);

        // Where the plant is closest to the camera, and the sun from the side only reaches the side that faces it.
        let at = |x: f32, y: f32| {
            let [x, y] = [x, -y].map(|part| ((part * 0.5 + 0.5) * 64.0) as usize);
            y * 64 + x
        };
        let depth = [at(0.0, 0.0), at(0.8, 0.0)].map(|i| from_z.shape[i].w);
        assert!(depth[0] > 0.75 && depth[1] < 0.7, "{depth:?}");
        let mean = |y: f32| {
            let some = (-8..8).map(|x| from_z.open[at(x as f32 / 20.0, y)]);
            some.sum::<Vec4>() / 16.0
        };
        let (top, bottom) = (mean(0.75), mean(-0.75));
        assert!(top.x > 0.5 && bottom.x < 0.25, "{top} {bottom}");
        // The second of them is from +z, which this picture shows.
        let middle = mean(0.0);
        assert!(
            middle.y > 0.5 && middle.y > 2.0 * middle.z.max(middle.w),
            "{middle}"
        );
    }

    #[test]
    fn the_sun_may_be_anywhere() {
        // A single leaf shades nothing, wherever the sun is.
        let mut plant = Plant::default();
        let leaf = Leaf {
            position: Vec3::Y,
            picture: 0,
            along: Vec3::X * 0.01,
            sway: Sway::default(),
            up: Vec3::Y,
            fold: 0.0,
        };
        let paint = Paint {
            map: None,
            factor: Vec3::ONE,
        };
        plant.leaf(&leaf, 1.0, Vec2::ONE, 1.0, &paint);
        let sun = Sun::new(&plant, plant.size());
        let open = sun.at(Vec3::Y, Vec3::Y);
        assert!((open - 1.0).abs().max_element() < 1e-2, "{open}");
    }

    #[test]
    fn colors_survive_the_compression() {
        const SIDE: usize = 16;
        let texels: Vec<[u8; 4]> = (0..SIDE * SIDE)
            .map(|i| {
                let (x, y) = ((i % SIDE) as u8, (i / SIDE) as u8);
                [40 + 4 * x, 90 + 6 * x, 20 + 2 * x, 17 * y]
            })
            .collect();
        let texture = Texture {
            format: Format::BC3_UNORM_BLOCK,
            color: false,
            width: SIDE as u32,
            height: SIDE as u32,
            levels: vec![compressed(&texels, SIDE).into()],
        };
        let small = Small::new(&texture).unwrap();
        for (i, texel) in texels.iter().enumerate() {
            let at = Vec2::new((i % SIDE) as f32 + 0.5, (i / SIDE) as f32 + 0.5) / SIDE as f32;
            let read = small.at(at) * 255.0;
            let wrong = (read - Vec4::from_array(texel.map(f32::from))).abs();
            assert!(wrong.max_element() < 8.0, "{i}: {read} for {texel:?}");
        }
    }

    #[test]
    fn dense_forests_are_darker_inside() {
        let place = |x: i32, z: i32| Place {
            root: Vec3::new(x as f32, 0.0, z as f32) * 5.0,
            height: 15.0,
            turned: 0.0,
            plant: 0,
        };
        let mut places: Vec<_> = (-5..=5)
            .flat_map(|x| (-5..=5).map(move |z| place(x, z)))
            .collect();
        places.push(place(100, 0));
        let crowding = crowding(&places);
        let (corner, middle, alone) = (crowding[0], crowding[60], crowding[121]);
        assert!(middle > 0.7 && corner < 0.6 * middle, "{corner} {middle}");
        assert_eq!(alone, 0.0);
    }
}
