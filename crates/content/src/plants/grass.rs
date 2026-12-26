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

/// The parts of the ground on which something may stand, to look up by place.
pub(crate) struct Ground {
    triangles: Vec<Triangle>,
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

    pub fn new(model: &ModelData) -> Self {
        let mut world: Vec<Mat4> = Vec::with_capacity(model.nodes.len());
        for node in &model.nodes {
            let parent = node.parent.map_or(Mat4::IDENTITY, |parent| world[parent]);
            world.push(parent * node.transform);
        }
        let mut ground = Self {
            triangles: Vec::new(),
            cells: HashMap::new(),
        };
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
                if normal.y > 0.7 {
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
        for x in low.0..=high.0 {
            for z in low.1..=high.1 {
                self.cells.entry((x, z)).or_default().push(number);
            }
        }
        self.triangles.push(triangle);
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

/// Adds grass to the model whose ground it stands on.
pub(crate) fn add(model: &mut ModelData, cards: &[Card]) {
    let ground = Ground::new(model);
    let place = |card: &Card| {
        let middle = card.middle();
        let spot = ground.at(middle)?;
        // Not on the road beside the grass.
        let same = |spread: f32| {
            (0..6).all(|i| {
                let (sin, cos) = (i as f32 * std::f32::consts::TAU / 6.0).sin_cos();
                let around = middle + Vec3::new(cos, 0.0, sin) * spread;
                let there = ground.at(around.with_y(spot.height));
                there.is_some_and(|there| there.material == spot.material)
            })
        };
        let spread = [SPREAD, SPREAD / 2.0, SPREAD / 5.0];
        let spread = spread.into_iter().find(|spread| same(*spread))?;
        Some(Seed {
            position: middle.with_y(spot.height),
            height: card.height.clamp(0.03, 0.5),
            normal: spot.normal,
            turned: spread,
            uv: spot.uv,
            source: spot.material,
            unused: 0,
        })
    };
    // Every tuft needs some look-ups, and there are half a million of them.
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let part = cards.len().div_ceil(threads).max(1);
    let seeds: Vec<Seed> = std::thread::scope(|scope| {
        let parts = cards
            .chunks(part)
            .map(|part| scope.spawn(move || part.iter().filter_map(place).collect::<Vec<_>>()));
        let parts: Vec<_> = parts.collect();
        let seeds = parts.into_iter().map(|part| part.join());
        seeds.flat_map(|part| part.expect("no panic")).collect()
    });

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
