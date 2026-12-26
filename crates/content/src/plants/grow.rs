//! Grows the branches and leaves of a tree.
//!
//! Branches of three orders grow from the trunk and from each other. The crown's shape limits how far
//! they reach. The twigs of the last order carry the leaves.

use std::f32::consts::TAU;

use acvk_renderer::scene::{Leaf, Sway};
use glam::{Quat, Vec2, Vec3};

use super::Random;
use super::species::{Order, Shape};

pub(super) struct Branch {
    /// From its start to its end.
    pub points: Vec<Vec3>,
    /// At each point.
    pub radii: Vec<f32>,
    pub phase: u8,
}

pub(super) struct Tree {
    /// The trunk comes first.
    pub branches: Vec<Branch>,
    /// Mixed, so that any first part of them has the shape of the whole crown. Inner ones come late.
    pub leaves: Vec<Leaf>,
}

/// The radius of the crown at a height, in all directions.
struct Crown<'a> {
    shape: &'a Shape,
    /// Sizes, turns and waves of its lumps.
    lumps: [(f32, f32, f32); 5],
}

impl Crown<'_> {
    fn has(&self, place: Vec3) -> bool {
        let at = place.y / self.shape.height;
        let profile = self.shape.crown;
        let Some(i) = profile.windows(2).position(|p| p[0].0 <= at && at < p[1].0) else {
            return false;
        };
        let [(low, from), (high, to)] = [profile[i], profile[i + 1]];
        let radius = from + (to - from) * (at - low) / (high - low);
        let angle = place.x.atan2(place.z);
        let lump = |(i, (size, turn, wave)): (usize, &(f32, f32, f32))| {
            size * ((i + 1) as f32 * angle + turn + wave * at).sin()
        };
        let lumps: f32 = self.lumps.iter().enumerate().map(lump).sum();
        Vec2::new(place.x, place.z).length()
            < radius * self.shape.height * (1.0 + self.shape.lumps * lumps)
    }
}

pub(super) fn grow(shape: &Shape, seed: u32) -> Tree {
    let mut random = Random::new(seed);
    let crown = Crown {
        shape,
        lumps: [1.0, 1.0, 0.8, 0.7, 0.6].map(|size| {
            let turn = random.between(0.0, TAU);
            (
                size * random.between(0.4, 1.0),
                turn,
                random.between(-9.0, 9.0),
            )
        }),
    };
    let mut grower = Grower {
        shape,
        crown,
        random,
        branches: Vec::new(),
        leaves: Vec::new(),
    };
    let trunk = grower.trunk();
    grower.branches.push(trunk);
    // Which branches the next order grows from.
    let mut parents = 0..1;
    for (number, order) in shape.orders.iter().enumerate() {
        let first = grower.branches.len();
        for parent in parents {
            grower.children(parent, order, number);
        }
        parents = first..grower.branches.len();
    }
    let leafy = if shape.needles { 1 } else { parents.start };
    for twig in leafy..parents.end {
        grower.leaves_of(twig);
    }
    let mut tree = Tree {
        branches: grower.branches,
        leaves: grower.leaves,
    };
    shade(&mut tree.leaves);
    // Outer leaves come first more often than inner ones.
    let mut order: Vec<_> = (tree.leaves.drain(..))
        .map(|leaf| {
            (
                grower.random.next() + f32::from(leaf.sway.shade) / 450.0,
                leaf,
            )
        })
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    tree.leaves = order.into_iter().map(|(_, leaf)| leaf).collect();
    tree
}

/// How far the wind moves a point. It only depends on the place, so that nothing breaks apart.
pub(super) fn sway(shape: &Shape, place: Vec3) -> u8 {
    let high = (place.y / shape.height).clamp(0.0, 1.0);
    let out = (Vec2::new(place.x, place.z).length() / (0.4 * shape.height)).min(1.0);
    ((0.45 * high * high.sqrt() + 0.55 * out * out.sqrt()) * 255.0) as u8
}

struct Grower<'a> {
    shape: &'a Shape,
    crown: Crown<'a>,
    random: Random,
    branches: Vec<Branch>,
    leaves: Vec<Leaf>,
}

impl Grower<'_> {
    fn trunk(&mut self) -> Branch {
        const STEPS: usize = 24;
        let shape = self.shape;
        let height = shape.height * shape.trunk;
        let mut place = Vec3::ZERO;
        let mut lean = Vec3::ZERO;
        let mut points = vec![place - Vec3::Y * 0.4];
        let mut radii = vec![shape.radius * 1.5];
        for i in 0..=STEPS {
            let at = i as f32 / STEPS as f32;
            points.push(place);
            let foot = 1.0 + 0.5 * (-place.y / (2.0 * shape.radius)).exp();
            radii.push((shape.radius * foot * (1.0 - at).powf(0.8)).max(0.02));
            lean = lean * 0.8 + self.random.in_ball() * shape.trunk_wobble;
            // Back towards the middle.
            let back = -place.with_y(0.0) * 0.02;
            place += (Vec3::Y + lean + back).normalize() * height / STEPS as f32;
        }
        Branch {
            points,
            radii,
            phase: 0,
        }
    }

    fn children(&mut self, parent: usize, order: &Order, number: usize) {
        let height = self.shape.height;
        let from = &self.branches[parent];
        let lengths: Vec<f32> = from
            .points
            .windows(2)
            .map(|p| p[0].distance(p[1]))
            .collect();
        let length: f32 = lengths.iter().sum();
        let count = order.per_height * length / height * (1.0 - order.start);
        let count = (count + self.random.next()) as usize;
        let mut turn = self.random.between(0.0, TAU);
        for i in 0..count {
            let part = (i as f32 + self.random.next()) / count as f32;
            let at = order.start + (0.98 - order.start) * part;
            // The place on the parent.
            let from = &self.branches[parent];
            let mut rest = at * length;
            let mut segment = 0;
            while segment + 1 < lengths.len() && rest > lengths[segment] {
                rest -= lengths[segment];
                segment += 1;
            }
            let along = rest / lengths[segment].max(1e-6);
            let (a, b) = (from.points[segment], from.points[segment + 1]);
            let start = a.lerp(b, along);
            let thick = from.radii[segment] * (1.0 - along) + from.radii[segment + 1] * along;
            let axis = (b - a).normalize_or(Vec3::Y);
            let phase = if number == 0 {
                (self.random.next() * 256.0) as u8
            } else {
                from.phase
            };

            // All around by the golden angle, or to the left and right.
            turn += 2.4;
            let level = axis
                .cross(Vec3::Y)
                .normalize_or(axis.any_orthonormal_vector());
            let around = Quat::from_axis_angle(axis, turn) * axis.any_orthonormal_vector();
            let side = if i % 2 == 0 { level } else { -level };
            let out = around
                .lerp(side, order.flat)
                .reject_from(axis)
                .normalize_or(level);
            let angle = order.angle.0 + (order.angle.1 - order.angle.0) * at;
            let angle = (angle + self.random.between(-10.0, 10.0)).to_radians();
            let direction = axis * angle.cos() + out * angle.sin();

            let longest = order.length * length * self.random.between(0.7, 1.1);
            // Shorter towards the parent's end. The crown takes care of that for the trunk.
            let longest = if number == 0 {
                longest
            } else {
                longest * (1.0 - 0.65 * at)
            };
            let radius = (thick * 0.55).min(longest * 0.013 + 0.002);
            if let Some(branch) = self.branch(start, direction, longest, radius, order, phase) {
                self.branches.push(branch);
            }
        }
    }

    fn branch(
        &mut self,
        start: Vec3,
        mut direction: Vec3,
        length: f32,
        radius: f32,
        order: &Order,
        phase: u8,
    ) -> Option<Branch> {
        let steps = ((length / 0.45) as usize).clamp(2, 14);
        let step = length / steps as f32;
        let mut points = vec![start];
        for i in 0..steps {
            let last = points[points.len() - 1];
            let next = last + direction * step;
            if (i > 0 || length < 1.0) && !self.crown.has(next) {
                break;
            }
            points.push(next);
            let turned = direction
                + self.random.in_ball() * order.wobble
                + Vec3::Y * order.rise * step / length.max(1.0) * 1.6;
            direction = turned.normalize_or(direction);
        }
        if points.len() < 2 {
            return None;
        }
        let last = points.len() - 1;
        let radii = (0..=last)
            .map(|i| (radius * (1.0 - 0.85 * i as f32 / last as f32)).max(0.0025))
            .collect();
        Some(Branch {
            points,
            radii,
            phase,
        })
    }

    fn leaves_of(&mut self, twig: usize) {
        let shape = self.shape;
        let twig = &self.branches[twig];
        let random = &mut self.random;
        let mut turn = random.between(0.0, TAU);
        let mut until = random.next() * shape.leaf_step;
        let last = twig.points.len() - 2;
        for (i, pair) in twig.points.windows(2).enumerate() {
            let length = pair[0].distance(pair[1]);
            let axis = (pair[1] - pair[0]).normalize_or(Vec3::Y);
            let mut add = |place: Vec3, spread: f32, random: &mut Random| {
                turn += 2.4;
                let around = Quat::from_axis_angle(axis, turn) * axis.any_orthonormal_vector();
                let outward = place.with_y(0.0).normalize_or(Vec3::Y);
                let along = if shape.needles {
                    // Around the twig, but few below it.
                    axis + around.with_y(around.y.abs() * 0.6) * spread
                } else {
                    axis * 0.5 + around * spread + outward * 0.2
                };
                let along = along + random.in_ball() * 0.35 - Vec3::Y * shape.leaf_droop;
                let along = along.normalize_or(axis);
                let up = Vec3::Y + outward * 0.35 + random.in_ball() * 0.75;
                let up = up
                    .reject_from(along)
                    .normalize_or(along.any_orthonormal_vector());
                self.leaves.push(Leaf {
                    position: place,
                    picture: (random.next() * 6.0) as u32,
                    along: along * shape.leaf_length * random.between(0.7, 1.15),
                    sway: Sway {
                        amount: sway(shape, place),
                        phase: twig.phase,
                        ..Default::default()
                    },
                    up,
                    fold: random.between(0.05, 0.45),
                });
            };
            while until < length {
                add(pair[0] + axis * until, 0.85, random);
                until += shape.leaf_step * random.between(0.7, 1.3);
            }
            until -= length;
            if i == last {
                add(pair[1], 0.1, random);
            }
        }
    }
}

/// Finds how much the leaves around each leaf block the sky.
fn shade(leaves: &mut [Leaf]) {
    const CELL: f32 = 0.8;
    const DIRECTIONS: [Vec3; 7] = [
        Vec3::Y,
        Vec3::new(0.7, 0.7, 0.0),
        Vec3::new(-0.35, 0.7, 0.6),
        Vec3::new(-0.35, 0.7, -0.6),
        Vec3::new(-0.98, 0.15, 0.0),
        Vec3::new(0.5, 0.15, 0.85),
        Vec3::new(0.5, 0.15, -0.85),
    ];
    let mut cells = std::collections::HashMap::new();
    let cell = |place: Vec3| (place / CELL).floor().as_ivec3().to_array();
    for leaf in leaves.iter() {
        let area = leaf.along.length_squared() * 0.5;
        *cells.entry(cell(leaf.position)).or_insert(0.0) += area;
    }
    let mut known = std::collections::HashMap::new();
    for leaf in leaves {
        let shade = known.entry(cell(leaf.position)).or_insert_with_key(|key| {
            let middle = (glam::IVec3::from_array(*key).as_vec3() + 0.5) * CELL;
            let open = DIRECTIONS.map(|direction| {
                let blocked = (1..=7).map(|step| {
                    let place = middle + direction * (step as f32 * CELL);
                    cells.get(&cell(place)).copied().unwrap_or(0.0)
                });
                // Leaves point in all directions, so half of their area blocks a way.
                (-0.5 * blocked.sum::<f32>() / (CELL * CELL)).exp()
            });
            let open = open.iter().sum::<f32>() / open.len() as f32;
            // Light also comes through and off the leaves.
            ((1.0 - open) * 0.75 * 255.0) as u8
        });
        leaf.sway.shade = *shade;
    }
}
