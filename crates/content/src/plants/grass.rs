//! Puts tufts of grass where AC has pictures of grass.

use std::collections::{BTreeMap, HashMap};

use acvk_renderer::scene::{Foliage, FoliageKind, Material, ModelData, Seed, Surface};
use glam::{Mat4, Vec2, Vec3};

use super::cards::Card;

/// Blades on a square metre, seen from close by. AC's pictures may stand closer or farther apart.
const DENSITY: f32 = 1800.0;
/// The most blades of a tuft.
const MOST_BLADES: u32 = 1400;
/// Tufts are culled in squares of this size, in metres.
const CELL: f32 = 8.0;
/// How far blades stand from the middle of their tuft, if there is room.
const SPREAD: f32 = 0.75;
/// On tracks with fewer tufts on a square metre than this, there are more between them.
const SPARSE: f32 = 1.2;
/// The highest grass.
const HIGHEST: f32 = 0.5;

/// The parts of the ground on which something may stand, to look up by place.
struct Ground {
    triangles: Vec<Triangle>,
    /// Only those that somebody asks for.
    cells: HashMap<(i32, i32), Vec<u32>>,
}

struct Triangle {
    corners: [Vec3; 3],
    uv: [Vec2; 3],
    normal: Vec3,
    material: u32,
}

struct Spot {
    height: f32,
    normal: Vec3,
    uv: Vec2,
    material: u32,
}

impl Ground {
    const CELL: f32 = 4.0;

    /// `places` are those to look up, with everything that is closer to them than a cell is wide.
    fn new(model: &ModelData, places: impl Iterator<Item = Vec3>) -> Self {
        let mut world: Vec<Mat4> = Vec::with_capacity(model.nodes.len());
        for node in &model.nodes {
            let parent = node.parent.map_or(Mat4::IDENTITY, |parent| world[parent]);
            world.push(parent * node.transform);
        }
        let mut ground = Self {
            triangles: Vec::new(),
            cells: HashMap::new(),
        };
        let mut corners = (Vec3::MAX, Vec3::MIN);
        for place in places {
            corners = (corners.0.min(place), corners.1.max(place));
            let (x, z) = Self::cell(place);
            for (x, z) in (-1..=1).flat_map(|i| (-1..=1).map(move |j| (x + i, z + j))) {
                ground.cells.entry((x, z)).or_default();
            }
        }
        let bounds = (corners.0 - Self::CELL, corners.1 + Self::CELL);
        for mesh in &model.meshes {
            let material = &model.materials[mesh.material];
            // Other versions of what is there already.
            if material.surface != Surface::Opaque || mesh.distances.0 > 0.0 {
                continue;
            }
            let to_world = &world[mesh.node];
            for triangle in model.indices[mesh.index_range()].as_chunks::<3>().0 {
                let vertices =
                    triangle.map(|i| &model.vertices[mesh.first_vertex as usize + i as usize]);
                let corners = vertices.map(|v| to_world.transform_point3(v.position));
                let [a, b, c] = corners;
                let normal = (b - a).cross(c - a).normalize_or_zero();
                let (low, high) = (a.min(b).min(c), a.max(b).max(c));
                let near = low.cmple(bounds.1).all() && high.cmpge(bounds.0).all();
                if normal.y > 0.7 && near {
                    ground.add(Triangle {
                        corners,
                        uv: vertices.map(|v| v.uv),
                        normal,
                        material: mesh.material as u32,
                    });
                }
            }
        }
        ground
    }

    fn cell(place: Vec3) -> (i32, i32) {
        let cell = (place / Self::CELL).floor().as_ivec3();
        (cell.x, cell.z)
    }

    fn add(&mut self, triangle: Triangle) {
        let [a, b, c] = triangle.corners;
        let (low, high) = (Self::cell(a.min(b).min(c)), Self::cell(a.max(b).max(c)));
        // Nobody needs the grass on the hills.
        if (high.0 - low.0) * (high.1 - low.1) > 10_000 {
            return;
        }
        let number = self.triangles.len() as u32;
        let mut used = false;
        for x in low.0..=high.0 {
            for z in low.1..=high.1 {
                if let Some(cell) = self.cells.get_mut(&(x, z)) {
                    cell.push(number);
                    used = true;
                }
            }
        }
        if used {
            self.triangles.push(triangle);
        }
    }

    /// The ground that is the closest to a point, above or below it.
    fn at(&self, place: Vec3) -> Option<Spot> {
        const REACH: f32 = 0.6;
        let near = self.cells.get(&Self::cell(place))?;
        let spots = near.iter().filter_map(|i| {
            let triangle = &self.triangles[*i as usize];
            let flat = triangle
                .corners
                .map(|c| Vec2::new(c.x - place.x, c.z - place.z));
            let parts = [
                flat[1].perp_dot(flat[2]),
                flat[2].perp_dot(flat[0]),
                flat[0].perp_dot(flat[1]),
            ];
            let sum: f32 = parts.iter().sum();
            let parts = parts.map(|part| part / sum);
            if sum == 0.0 || parts.iter().any(|part| *part < -1e-4) {
                return None;
            }
            let height = (0..3)
                .map(|i| triangle.corners[i].y * parts[i])
                .sum::<f32>();
            Some(Spot {
                height,
                normal: triangle.normal,
                uv: (0..3).map(|i| triangle.uv[i] * parts[i]).sum(),
                material: triangle.material,
            })
        });
        let far = |spot: &Spot| (spot.height - place.y).abs();
        spots
            .filter(|spot| far(spot) < REACH)
            .min_by(|a, b| far(a).total_cmp(&far(b)))
    }
}

/// Every tuft needs some look-ups, and there are half a million of them.
fn in_parts<T: Sync>(all: &[T], place: impl Fn(&T) -> Option<Seed> + Sync) -> Vec<Seed> {
    let place = &place;
    let part = all.len().div_ceil(crate::threads()).max(1);
    std::thread::scope(|scope| {
        let parts = all
            .chunks(part)
            .map(|part| scope.spawn(move || part.iter().filter_map(place).collect::<Vec<_>>()));
        let parts: Vec<_> = parts.collect();
        let seeds = parts.into_iter().map(|part| part.join());
        seeds.flat_map(|part| part.expect("no panic")).collect()
    })
}

/// Places between tufts that stand far from each other, with the height and the ground that the grass there should
/// have. AC's pictures are wider than our tufts, and the lawn below them looks like grass from afar.
fn between(seeds: &[Seed]) -> Vec<(Vec3, f32, u32)> {
    let cell = |place: Vec3| (place.x.floor() as i32, place.z.floor() as i32);
    let mut metres: std::collections::HashSet<_> =
        seeds.iter().map(|seed| cell(seed.position)).collect();
    let mut areas = HashMap::<_, u32>::new();
    for seed in seeds {
        let (x, z) = cell(seed.position);
        *areas.entry((x >> 2, z >> 2)).or_default() += 1;
    }
    let mut counts: Vec<_> = areas.values().copied().collect();
    counts.sort_unstable();
    if counts.is_empty() || counts[counts.len() / 2] as f32 >= SPARSE * 16.0 {
        return Vec::new();
    }
    let mut random = super::Random::new(1);
    let mut places = Vec::new();
    for seed in seeds {
        let (x, z) = cell(seed.position);
        for (dx, dz) in (-2..=2).flat_map(|dx| (-2..=2).map(move |dz| (dx, dz))) {
            if dx * dx + dz * dz > 5 || !metres.insert((x + dx, z + dz)) {
                continue;
            }
            let mut in_metre = |metre: i32| metre as f32 + random.between(0.1, 0.9);
            let at = Vec3::new(in_metre(x + dx), seed.position.y, in_metre(z + dz));
            // Up or down the slope.
            let way = at - seed.position;
            let up = -way.dot(seed.normal.with_y(0.0)) / seed.normal.y.max(0.5);
            let height = seed.height * random.between(0.45, 0.75);
            places.push((at + Vec3::Y * up, height, seed.source));
        }
    }
    places
}

/// Adds grass to the model whose ground it stands on.
pub(crate) fn add(model: &mut ModelData, cards: &[Card]) {
    let ground = Ground::new(model, cards.iter().map(Card::place));
    // Looks for ground at a place, which may have to be of one kind.
    let place = |place: Vec3, height: f32, wanted: Option<u32>| {
        let spot = ground.at(place)?;
        if wanted.is_some_and(|wanted| wanted != spot.material) {
            return None;
        }
        // Not on the road beside the grass.
        let same = |spread: f32| {
            (0..6).all(|i| {
                let (sin, cos) = (i as f32 * std::f32::consts::TAU / 6.0).sin_cos();
                let around = place + Vec3::new(cos, 0.0, sin) * spread;
                let there = ground.at(around.with_y(spot.height));
                there.is_some_and(|there| there.material == spot.material)
            })
        };
        let spread = [SPREAD, SPREAD / 2.0, SPREAD / 5.0];
        let spread = spread.into_iter().find(|spread| same(*spread))?;
        Some(Seed {
            position: place.with_y(spot.height),
            height: height.clamp(0.03, HIGHEST),
            normal: spot.normal,
            turned: spread,
            uv: spot.uv,
            source: spot.material,
            unused: 0,
        })
    };
    let mut seeds = in_parts(cards, |card| place(card.place(), card.height, None));
    let between = between(&seeds);
    if !between.is_empty() {
        // One even lawn, not hills with lower grass around them.
        seeds.iter_mut().for_each(|seed| seed.height *= 0.7);
    }
    seeds.extend(in_parts(&between, |(at, height, material)| {
        place(*at, *height, Some(*material))
    }));

    let mut cells: BTreeMap<(i32, i32), Vec<Seed>> = BTreeMap::new();
    for seed in seeds {
        let cell = (seed.position / CELL).floor().as_ivec3();
        cells.entry((cell.x, cell.z)).or_default().push(seed);
    }
    let material = model.materials.len();
    model.materials.push(Material {
        // Not as shiny as single blades are: they stand in each other's way.
        roughness: 0.9,
        reflectance: 0.015,
        translucency: 0.3,
        foliage: true,
        ..Default::default()
    });
    let node = root(model);
    for seeds in cells.values() {
        // The part of the cell that has grass, in square metres.
        let mut metres: Vec<_> = seeds
            .iter()
            .map(|seed| (seed.position.x as i32, seed.position.z as i32))
            .collect();
        metres.sort_unstable();
        metres.dedup();
        let blades = DENSITY * metres.len() as f32 / seeds.len() as f32;
        let blades = (blades as u32).clamp(8, MOST_BLADES);
        // A mesh has at most 65536 blades.
        for seeds in seeds.chunks((65536 / blades) as usize) {
            let first = model.seeds.len() as u32;
            let around = |(low, high): (Vec3, Vec3), seed: &Seed| {
                let room = Vec3::splat(SPREAD + seed.height);
                (
                    low.min(seed.position - room),
                    high.max(seed.position + room),
                )
            };
            model.foliage.push(Foliage {
                node,
                material,
                kind: FoliageKind::Grass {
                    seeds: first..first + seeds.len() as u32,
                    blades,
                },
                corners: seeds.iter().fold((Vec3::MAX, Vec3::MIN), around),
                size: 0.007,
                width: 0.0,
                pictures: (1, 1),
                tint: Vec3::ONE,
                // As with AC's pictures of grass.
                cast_shadows: false,
                stand_in: 0.0,
            });
            model.seeds.extend_from_slice(seeds);
        }
    }
}

/// A node that does not move anything.
pub(super) fn root(model: &mut ModelData) -> usize {
    model.nodes.push(acvk_renderer::scene::Node {
        name: "plants".into(),
        parent: None,
        transform: Mat4::IDENTITY,
    });
    model.nodes.len() - 1
}
