//! Guardrails as they are built: overlapping beams, bolts, spacers and posts, along the line of AC's own.
//!
//! AC's rails are strips with painted bolts. Each has a flat back, from which we take its line. A car hits
//! AC's own collision mesh, so the face of ours must be where that of the original is.

use std::collections::{BTreeMap, HashMap};
use std::f32::consts::{FRAC_PI_2, TAU};

use acvk_renderer::scene::{self, Material, ModelData, Texture, Vertex};
use glam::{Mat4, Vec2, Vec3};

use crate::ini;
use crate::kn5::Mesh;
use crate::plants::Random;
use crate::plants::cards::{pieces, track_file};

/// Which meshes of a track are guardrails that we can replace.
#[derive(Clone, Debug)]
pub(crate) struct RailRule {
    material: String,
    /// The distances at which the versions for near and far are drawn.
    near: (f32, f32),
    far: (f32, f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Version {
    Near,
    Far,
}

pub(crate) fn rules(track: &str) -> Vec<RailRule> {
    let text = track_file(track).unwrap_or_default();
    let sections = ini::parse(&text);
    let sections = sections.into_iter();
    let rule = |section: ini::Section| {
        let distances = |key| {
            let (from, to) = section.get(key)?.split_once(',')?;
            Some((from.trim().parse().ok()?, to.trim().parse().ok()?))
        };
        Some(RailRule {
            material: section.get("MATERIAL")?.to_string(),
            near: distances("NEAR")?,
            far: distances("FAR")?,
        })
    };
    sections
        .filter(|section| section.name.starts_with("RAILS_"))
        .filter_map(rule)
        .collect()
}

impl RailRule {
    pub fn has(&self, material: &str) -> bool {
        self.material == material
    }

    /// None for other things of the same material.
    pub fn version(&self, distances: (f32, f32)) -> Option<Version> {
        if distances == self.near {
            Some(Version::Near)
        } else {
            (distances == self.far).then_some(Version::Far)
        }
    }
}

/// The line of one rail: the middle of its flat back.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Strip {
    points: Vec<Vec3>,
    /// Away from the face.
    back: Vec3,
}

/// The flat backs of the rails in a mesh.
pub(crate) fn strips(mesh: &Mesh, to_world: impl Fn(Vec3) -> Vec3) -> Vec<Strip> {
    let turn = |n: Vec3| to_world(n) - to_world(Vec3::ZERO);
    let strip = |piece: Vec<usize>| {
        let normals = piece.iter().map(|i| turn(mesh.vertices[*i].normal));
        let normals: Vec<Vec3> = normals.collect();
        if normals.iter().any(|n| n.y.abs() > 0.05) {
            return None;
        }
        // At each place there must be one point at the lower and one at the upper edge.
        let mut places: Vec<Vec<Vec3>> = Vec::new();
        for i in &piece {
            let place = to_world(mesh.vertices[*i].position);
            let same = |other: &&mut Vec<Vec3>| (other[0] - place).with_y(0.0).length() < 0.03;
            match places.iter_mut().find(same) {
                Some(list) => list.push(place),
                None => places.push(vec![place]),
            }
        }
        let mut points = Vec::new();
        for place in &places {
            // A corner may be there twice.
            let heights = place.iter().map(|p| p.y);
            let low = heights.clone().fold(f32::MAX, f32::min);
            let high = heights.fold(f32::MIN, f32::max);
            if !(HEIGHT - 0.04..HEIGHT + 0.04).contains(&(high - low)) {
                return None;
            }
            points.push(place[0].with_y((low + high) / 2.0));
        }
        if points.len() < 2 {
            return None;
        }
        // From one end to the other. They are nearly straight.
        let far = |a: &Vec3, b: &Vec3| {
            a.distance_squared(points[0])
                .total_cmp(&b.distance_squared(points[0]))
        };
        let end = *points.iter().max_by(|a, b| far(a, b))?;
        points.sort_by(|a, b| a.distance_squared(end).total_cmp(&b.distance_squared(end)));
        let back = normals.iter().sum::<Vec3>().with_y(0.0).normalize_or_zero();
        (back != Vec3::ZERO).then_some(Strip { points, back })
    };
    pieces(mesh).into_iter().filter_map(strip).collect()
}

/// Of one beam.
const HEIGHT: f32 = 0.305;
/// How far the crests of AC's rails are in front of their backs, and the edges of ours.
const CREST: f32 = 0.142;
const EDGE: f32 = 0.084;
/// The upper half of a beam's section: height over its middle, and the place between edge and crest.
const HALF_SECTION: [(f32, f32); 9] = [
    (0.018, 0.0),
    (0.030, 0.1),
    (0.052, 0.82),
    (0.064, 0.98),
    (0.085, 1.0),
    (0.100, 0.93),
    (0.132, 0.2),
    (0.142, 0.05),
    (0.152, 0.0),
];
const SHEET: f32 = 0.004;
/// Metres between two posts. Beams reach over two such parts, and over each other.
const POSTS: f32 = 2.0;
const OVERLAP: f32 = 0.32;
/// The painted part at the end of a rail, and the radius of its bend.
const PAINTED: f32 = 0.6;
const BEND: f32 = 0.16;
/// Meshes are cut into squares of this size.
const CELL: f32 = 16.0;

/// A rail of many strips.
struct Line {
    points: Vec<Vec3>,
    /// The way along the line up to each point.
    ways: Vec<f32>,
    /// 1 if the back is to the left of the line's direction, else -1.
    side: f32,
    /// How much of the start and of the end is painted and bent, if nothing follows there.
    ends: [bool; 2],
}

impl Line {
    fn new(points: Vec<Vec3>, side: f32, ends: [bool; 2]) -> Self {
        let mut line = Self {
            points,
            ways: Vec::new(),
            side,
            ends,
        };
        for (at_start, free) in [(true, ends[0]), (false, ends[1])] {
            if !free {
                continue;
            }
            if at_start {
                line.points.reverse();
                line.side = -line.side;
            }
            let count = line.points.len();
            let last = line.points[count - 1];
            let along = (last - line.points[count - 2])
                .with_y(0.0)
                .normalize_or(Vec3::X);
            let back = line.back_of(along);
            // AC's own rail may be bent at its end.
            let before = line.points.iter().rev().find(|p| p.distance(last) > 1.5);
            let before = before.map_or(along, |p| (last - *p).with_y(0.0).normalize_or(along));
            const STEPS: usize = 5;
            let steps = if along.dot(before) > 0.85 { STEPS } else { 0 };
            for step in 1..=steps {
                let (sin, cos) = (step as f32 / STEPS as f32 * FRAC_PI_2 * 1.1).sin_cos();
                line.points
                    .push(last + (along * sin + back * (1.0 - cos)) * BEND);
            }
            if at_start {
                line.points.reverse();
                line.side = -line.side;
            }
        }
        let mut way = 0.0;
        line.ways.push(0.0);
        for pair in line.points.windows(2) {
            way += pair[0].distance(pair[1]);
            line.ways.push(way);
        }
        line
    }

    fn back_of(&self, along: Vec3) -> Vec3 {
        Vec3::Y.cross(along) * self.side
    }

    fn length(&self) -> f32 {
        self.ways[self.ways.len() - 1]
    }

    /// The place on the line, its direction and the direction away from the face.
    fn at(&self, way: f32) -> (Vec3, Vec3, Vec3) {
        let last = self.points.len() - 1;
        let i = self.ways.partition_point(|w| *w <= way).clamp(1, last) - 1;
        let part = (way - self.ways[i]) / (self.ways[i + 1] - self.ways[i]).max(1e-6);
        let along = |i: usize| {
            let i = i.min(last - 1);
            (self.points[i + 1] - self.points[i])
                .with_y(0.0)
                .normalize_or(Vec3::X)
        };
        // Bends are shared by both sides.
        let direction = if part < 0.02 && i > 0 {
            along(i - 1) + along(i)
        } else if part > 0.98 && i + 1 < last {
            along(i) + along(i + 1)
        } else {
            along(i)
        };
        let direction = direction.normalize_or(Vec3::X);
        let place = self.points[i].lerp(self.points[i + 1], part);
        (place, direction, self.back_of(direction))
    }
}

/// Joins strips whose ends meet.
fn lines(strips: &[Strip]) -> Vec<Line> {
    let key = |place: Vec3| (place * 10.0).round().as_ivec3();
    let mut ends: HashMap<glam::IVec3, Vec<(usize, bool)>> = HashMap::new();
    for (i, strip) in strips.iter().enumerate() {
        for (place, last) in [
            (strip.points[0], false),
            (strip.points[strip.points.len() - 1], true),
        ] {
            ends.entry(key(place)).or_default().push((i, last));
        }
    }
    let mut used = vec![false; strips.len()];
    // The strip that goes on from a place, away from it.
    let next = |place: Vec3, back: Vec3, used: &[bool]| {
        let around =
            (-1..=1).flat_map(|x| (-1..=1).flat_map(move |y| (-1..=1).map(move |z| (x, y, z))));
        let near =
            around.filter_map(|(x, y, z)| ends.get(&(key(place) + glam::IVec3::new(x, y, z))));
        near.flatten()
            .map(|(i, last)| {
                let points = &strips[*i].points;
                let start = if *last {
                    points[points.len() - 1]
                } else {
                    points[0]
                };
                (start.distance(place), *i, *last)
            })
            .filter(|(far, i, _)| *far < 0.08 && !used[*i] && strips[*i].back.dot(back) > 0.5)
            .min_by(|a, b| a.0.total_cmp(&b.0))
    };
    let free = |place: Vec3, own: &[Vec3]| {
        !strips.iter().any(|strip| {
            let ends = [strip.points[0], strip.points[strip.points.len() - 1]];
            // Not the rails above and below.
            let near = |end: &Vec3| end.distance(place) < 0.5 && (end.y - place.y).abs() < 0.15;
            ends.iter().any(|end| near(end) && !own.contains(end))
        })
    };
    let mut result = Vec::new();
    for first in 0..strips.len() {
        if used[first] {
            continue;
        }
        used[first] = true;
        let mut points = strips[first].points.clone();
        let back = strips[first].back;
        // First in one direction, then in the other.
        for _ in 0..2 {
            let mut current = back;
            while let Some((_, i, last)) = next(points[points.len() - 1], current, &used) {
                used[i] = true;
                current = strips[i].back;
                let mut more = strips[i].points.clone();
                if last {
                    more.reverse();
                }
                points.extend_from_slice(&more[1..]);
            }
            points.reverse();
        }
        let along = (strips[first].points[1] - strips[first].points[0]).normalize_or(Vec3::X);
        let start = points.iter().position(|p| *p == strips[first].points[0]);
        let forwards = start.is_some_and(|i| points.get(i + 1) == Some(&strips[first].points[1]));
        let side = Vec3::Y
            .cross(if forwards { along } else { -along })
            .dot(back)
            .signum();
        let closed = points[0].distance(points[points.len() - 1]) < 0.08;
        let ends = [points[0], points[points.len() - 1]].map(|end| !closed && free(end, &points));
        result.push(Line::new(points, side, ends));
    }
    result
}

/// What the parts are made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Beam,
    Painted,
    /// Only seen from close by.
    Bolt,
    Post,
}

type Triangles = (Vec<Vertex>, Vec<u32>);

#[derive(Default)]
struct Shapes {
    /// By cell of the ground.
    parts: BTreeMap<(Part, i32, i32), Triangles>,
}

impl Shapes {
    /// The lists for things of a kind around a place.
    fn at(&mut self, part: Part, place: Vec3) -> (&mut Vec<Vertex>, &mut Vec<u32>) {
        let cell = (place / CELL).floor().as_ivec3();
        let (vertices, indices) = self.parts.entry((part, cell.x, cell.z)).or_default();
        (vertices, indices)
    }
}

fn vertex(position: Vec3, normal: Vec3, uv: Vec2, tangent: Vec3) -> Vertex {
    Vertex {
        position,
        normal,
        uv,
        tangent,
        sway: Default::default(),
    }
}

/// Points around the section of a beam: height, place in front of the back, and normal in both. The front
/// goes from the top to the bottom. The first and last ones are the edges.
fn section() -> Vec<(Vec2, Vec2)> {
    let upper = HALF_SECTION.iter().rev().map(|(y, out)| (*y, *out));
    let lower = HALF_SECTION.iter().map(|(y, out)| (-*y, *out));
    let points: Vec<Vec2> = upper
        .chain(lower)
        .map(|(y, out)| Vec2::new(y, EDGE + (CREST - EDGE) * out))
        .collect();
    let normal = |i: usize| {
        let (a, b) = (
            points[i.saturating_sub(1)],
            points[(i + 1).min(points.len() - 1)],
        );
        Vec2::new(b.y - a.y, a.x - b.x).normalize_or(Vec2::Y)
    };
    (0..points.len()).map(|i| (points[i], normal(i))).collect()
}

fn beam(shapes: &mut Shapes, line: &Line, from: f32, to: f32, part: Part, overlaps: bool) {
    let section = section();
    // Where the shape changes.
    let mut ways = vec![from, to];
    ways.extend(
        line.ways
            .iter()
            .copied()
            .filter(|w| *w > from + 0.01 && *w < to - 0.01),
    );
    if overlaps {
        ways.extend([to - OVERLAP - 0.02, to - OVERLAP + 0.02]);
    }
    ways.sort_by(f32::total_cmp);
    let (vertices, indices) = shapes.at(part, line.at((from + to) / 2.0).0);
    let first = vertices.len() as u32;
    let count = section.len() as u32;
    for way in &ways {
        let (place, along, back) = line.at(*way);
        // On top of the beam that starts here.
        let lift = if overlaps && *way > to - OVERLAP {
            SHEET + 0.001
        } else {
            0.0
        };
        for (behind, sign) in [(0.0, 1.0), (SHEET, -1.0)] {
            for (point, normal) in &section {
                let out = point.y + lift - behind * normal.y;
                let position = place + Vec3::Y * (point.x - behind * normal.x) - back * out;
                let normal = (Vec3::Y * normal.x - back * normal.y) * sign;
                vertices.push(vertex(
                    position,
                    normal,
                    Vec2::new(*way, point.x + place.y) * 2.0,
                    along,
                ));
            }
        }
    }
    let mut quad = |a: u32, b: u32, c: u32, d: u32, flip: bool| {
        // Seen from its front, the line goes from left to right if the back is to its left.
        if flip {
            indices.extend([a, b, c, a, c, d].map(|i| first + i));
        } else {
            indices.extend([a, c, b, a, d, c].map(|i| first + i));
        }
    };
    let front = line.side > 0.0;
    for i in 0..ways.len() as u32 - 1 {
        let (this, next) = (i * 2 * count, (i + 1) * 2 * count);
        for j in 0..count - 1 {
            quad(this + j, this + j + 1, next + j + 1, next + j, front);
            let (this, next) = (this + count, next + count);
            quad(this + j, this + j + 1, next + j + 1, next + j, !front);
        }
        // The edges of the sheet.
        for (j, flip) in [(0, !front), (count - 1, front)] {
            quad(this + j, this + count + j, next + count + j, next + j, flip);
        }
    }
    // Its ends.
    for (row, flip) in [(0, !front), ((ways.len() as u32 - 1) * 2 * count, front)] {
        for j in 0..count - 1 {
            quad(
                row + j,
                row + j + 1,
                row + count + j + 1,
                row + count + j,
                flip,
            );
        }
    }
}

/// A button-headed bolt on a surface.
fn bolt(shapes: &mut Shapes, place: Vec3, normal: Vec3, radius: f32) {
    const SIDES: u32 = 8;
    let (vertices, indices) = shapes.at(Part::Bolt, place);
    let first = vertices.len() as u32;
    let (x, y) = normal.any_orthonormal_pair();
    for (reach, height, lean) in [(1.0, 0.0, 1.4), (0.75, 0.38, 0.7)] {
        for side in 0..SIDES {
            let (sin, cos) = (side as f32 / SIDES as f32 * TAU).sin_cos();
            let out = x * cos + y * sin;
            let position = place + (out * reach + normal * height) * radius;
            let normal = (normal + out * lean).normalize();
            vertices.push(vertex(position, normal, Vec2::new(cos, sin) * 0.02, x));
        }
    }
    vertices.push(vertex(place + normal * radius * 0.5, normal, Vec2::ZERO, x));
    for side in 0..SIDES {
        let next = (side + 1) % SIDES;
        let (a, b) = (first + side, first + next);
        indices.extend([a, b, b + SIDES, a, b + SIDES, a + SIDES]);
        indices.extend([a + SIDES, b + SIDES, first + 2 * SIDES]);
    }
}

/// A box without a bottom. The axes are half as long as its sides, and right-handed.
fn block(shapes: &mut Shapes, middle: Vec3, x: Vec3, y: Vec3, z: Vec3) {
    let (vertices, indices) = shapes.at(Part::Post, middle);
    for (n, u, v) in [(x, y, z), (-x, z, y), (y, z, x), (z, x, y), (-z, y, x)] {
        let first = vertices.len() as u32;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let uv = Vec2::new(a * u.length(), b * v.length()) * 2.0;
            let position = middle + n + u * a + v * b;
            vertices.push(vertex(position, n.normalize(), uv, u.normalize()));
        }
        indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
    }
}

/// Adds rails to a model in the world's space.
pub(crate) fn add(model: &mut ModelData, strips: &[Strip]) {
    if strips.is_empty() {
        return;
    }
    let lines = lines(strips);
    // Where there are rails, to find those above each other: by place, the heights.
    let mut stacks: HashMap<(i32, i32), Vec<(Vec3, f32)>> = HashMap::new();
    let square = |place: Vec3| {
        (
            (place.x * 2.0).floor() as i32,
            (place.z * 2.0).floor() as i32,
        )
    };
    for line in &lines {
        for step in 0..=(line.length() / 0.25) as usize {
            let place = line.at(step as f32 * 0.25).0;
            stacks
                .entry(square(place))
                .or_default()
                .push((place, place.y));
        }
    }
    // The heights of all rails at a place, from the lowest one.
    let heights = |place: Vec3| {
        let (x, z) = square(place);
        let around = (-1..=1).flat_map(|i| (-1..=1).map(move |j| (x + i, z + j)));
        let near = around.filter_map(|key| stacks.get(&key)).flatten();
        let mut heights: Vec<f32> = near
            .filter(|(other, y)| {
                (*other - place).with_y(0.0).length() < 0.2 && (*y - place.y).abs() < 1.5
            })
            .map(|(_, y)| *y)
            .collect();
        heights.sort_by(f32::total_cmp);
        heights
    };

    let section = section();
    // The surface at a height over the middle of a beam.
    let surface = |y: f32| {
        let i = section
            .partition_point(|(point, _)| point.x > y)
            .clamp(1, section.len() - 1);
        let ((a, m), (b, n)) = (section[i - 1], section[i]);
        let part = ((a.x - y) / (a.x - b.x)).clamp(0.0, 1.0);
        (a.y + (b.y - a.y) * part, m.lerp(n, part).normalize())
    };
    let mut shapes = Shapes::default();
    for line in &lines {
        let length = line.length();
        let painted = line
            .ends
            .map(|free| if free && length > 3.0 { PAINTED } else { 0.0 });
        let (from, to) = (painted[0], length - painted[1]);
        let parts = ((to - from) / POSTS).round().max(1.0) as usize;
        let step = (to - from) / parts as f32;
        let mut mount = |way: f32, y: f32, radius: f32| {
            let (place, _, back) = line.at(way);
            let (out, normal) = surface(y);
            let position = place + Vec3::Y * y - back * (out + SHEET);
            bolt(
                &mut shapes,
                position,
                Vec3::Y * normal.x - back * normal.y,
                radius,
            );
        };
        for i in 0..=parts {
            let way = (from + i as f32 * step).clamp(0.05, length - 0.05);
            mount(way, 0.0, 0.02);
            if i % 2 == 0 && i > 0 && i < parts {
                // Beams end behind the post, on top of the next one.
                for side in [-0.11, 0.11] {
                    for y in [0.118, 0.042, -0.042, -0.118] {
                        mount(way + side, y, 0.015);
                    }
                }
            }
        }
        for i in (0..parts).step_by(2) {
            let start = from + i as f32 * step;
            let end = from + (i + 2).min(parts) as f32 * step;
            let first = if i > 0 { start - OVERLAP / 2.0 } else { start };
            let last = end == to || i + 2 >= parts;
            let end = if last { end } else { end + OVERLAP / 2.0 };
            beam(&mut shapes, line, first, end, Part::Beam, !last);
        }
        if painted[0] > 0.0 {
            beam(&mut shapes, line, 0.0, from, Part::Painted, false);
        }
        if painted[1] > 0.0 {
            beam(&mut shapes, line, to, length, Part::Painted, false);
        }
        for i in 0..=parts {
            let way = (from + i as f32 * step).clamp(0.05, length - 0.05);
            let (place, along, back) = line.at(way);
            // A spacer between the beam and the post.
            let (near, far) = (EDGE - SHEET, -0.002);
            let middle = place - back * (near + far) / 2.0;
            let deep = back * (near - far) / 2.0;
            // Right-handed, whichever side the back is on.
            let wide = Vec3::Y.cross(back);
            block(&mut shapes, middle, wide * 0.05, Vec3::Y * 0.09, deep);
            let heights = heights(place);
            let lowest = heights.first().copied().unwrap_or(place.y);
            if place.y > lowest + 0.05 || along == Vec3::ZERO {
                continue;
            }
            // One post for all rails above each other: two flanges and a web.
            let top = heights.last().copied().unwrap_or(place.y) + 0.11;
            let foot = lowest - 0.75;
            let middle = place.with_y((top + foot) / 2.0);
            let high = Vec3::Y * (top - foot) / 2.0;
            block(
                &mut shapes,
                middle + back * 0.005,
                wide * 0.05,
                high,
                back * 0.004,
            );
            block(
                &mut shapes,
                middle + back * 0.055,
                wide * 0.003,
                high,
                back * 0.046,
            );
            block(
                &mut shapes,
                middle + back * 0.105,
                wide * 0.05,
                high,
                back * 0.004,
            );
        }
    }
    finish(model, shapes);
}

fn finish(model: &mut ModelData, shapes: Shapes) {
    let node = model.nodes.len();
    model.nodes.push(scene::Node {
        name: "rails".into(),
        parent: None,
        transform: Mat4::IDENTITY,
    });
    let texture = model.textures.len();
    model.textures.push(zinc([134.0, 138.0, 140.0]));
    model.textures.push(zinc([196.0, 82.0, 30.0]));
    let material = model.materials.len();
    model.materials.push(Material {
        diffuse_map: Some(texture),
        metallic: 0.85,
        roughness: 0.48,
        ..Default::default()
    });
    model.materials.push(Material {
        diffuse_map: Some(texture + 1),
        color: 0.8,
        roughness: 0.5,
        ..Default::default()
    });
    for ((part, ..), (vertices, indices)) in shapes.parts {
        model.meshes.push(scene::Mesh {
            hidden: false,
            node,
            material: material + usize::from(part == Part::Painted),
            first_index: model.indices.len() as u32,
            index_count: indices.len() as u32,
            first_vertex: model.vertices.len() as u32,
            cast_shadows: part != Part::Bolt,
            // A bolt is thinner than a pixel from there on.
            distances: (0.0, if part == Part::Bolt { 50.0 } else { 450.0 }),
            lods: Vec::new(),
        });
        model.vertices.extend(vertices);
        model.indices.extend(indices);
    }
}

/// Weathered steel with the crystals of a zinc coating. Alpha is the gloss.
fn zinc(color: [f32; 3]) -> Texture<'static> {
    const SIZE: usize = 256;
    const CELLS: usize = 26;
    let mut random = Random::new(7);
    let crystals: Vec<(Vec2, f32)> = (0..CELLS * CELLS)
        .map(|i| {
            let place = Vec2::new((i % CELLS) as f32, (i / CELLS) as f32);
            (
                place + Vec2::new(random.next(), random.next()),
                random.next(),
            )
        })
        .collect();
    let dirt: Vec<(Vec2, f32, f32)> = (0..6)
        .map(|i| {
            let wave = Vec2::new((1 + i % 3) as f32, (i / 2) as f32) * TAU / SIZE as f32;
            (wave, random.next() * TAU, 1.0 / (1 + i) as f32)
        })
        .collect();
    let mut level: Vec<[f32; 4]> = Vec::with_capacity(SIZE * SIZE);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let place = Vec2::new(x as f32, y as f32);
            let at = place * CELLS as f32 / SIZE as f32;
            let (mut nearest, mut tone) = (f32::MAX, 0.0);
            for dy in 0..3 {
                for dx in 0..3 {
                    let cell = [at.x as i32 + dx - 1, at.y as i32 + dy - 1];
                    let [cx, cy] = cell.map(|c| c.rem_euclid(CELLS as i32) as usize);
                    let (mut point, own) = crystals[cy * CELLS + cx];
                    point += Vec2::new((cell[0] - cx as i32) as f32, (cell[1] - cy as i32) as f32);
                    let far = point.distance_squared(at);
                    if far < nearest {
                        (nearest, tone) = (far, own);
                    }
                }
            }
            let waves = dirt
                .iter()
                .map(|(wave, turn, size)| (wave.dot(place) + turn).sin() * size);
            let stain = waves.sum::<f32>() * 0.09;
            let bright = 0.92 + 0.12 * tone + stain + 0.04 * random.next();
            let [r, g, b] = color.map(|c| (c * bright).min(255.0));
            level.push([r, g, b, (0.6 + 0.35 * tone + stain).clamp(0.2, 1.0) * 255.0]);
        }
    }
    crate::plants::with_smaller_levels(level, SIZE, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two strips of 10 m on a gentle bend, and two more above them.
    fn some_strips() -> Vec<Strip> {
        let point = |i: f32, y: f32| Vec3::new(i * 2.5, y, 0.01 * (i * 2.5).powi(2));
        let strip = |from: usize, y: f32| Strip {
            points: (from..=from + 4).map(|i| point(i as f32, y)).collect(),
            back: Vec3::Z,
        };
        let mut turned = strip(4, 0.6);
        turned.points.reverse();
        vec![strip(0, 0.6), turned, strip(4, 0.93), strip(0, 0.93)]
    }

    #[test]
    fn strips_become_lines_with_free_ends() {
        let lines = lines(&some_strips());
        assert_eq!(lines.len(), 2);
        for line in &lines {
            assert_eq!(line.ends, [true, true]);
            assert!((20.2..21.5).contains(&line.length()), "{}", line.length());
            let (_, _, back) = line.at(10.0);
            assert!(back.z > 0.9, "{back}");
        }
    }

    #[test]
    fn faces_look_away_from_the_back_and_stay_in_place() {
        let mut model = ModelData::default();
        add(&mut model, &some_strips());
        let mut crest = f32::MIN;
        for mesh in &model.meshes {
            for triangle in model.indices[mesh.index_range()].as_chunks::<3>().0 {
                let [a, b, c] = triangle.map(|i| &model.vertices[(mesh.first_vertex + i) as usize]);
                let flat = (b.position - a.position).cross(c.position - a.position);
                let normal = a.normal + b.normal + c.normal;
                if flat.length() > 1e-5 {
                    // Edges and ends of a sheet borrow the normals of its sides.
                    let agrees = flat.normalize().dot(normal.normalize_or_zero());
                    assert!(agrees > -0.4, "{agrees} {a:?} {b:?} {c:?}");
                }
                // In the middle, where the line is known.
                let x = a.position.x;
                if (5.0..7.5).contains(&x) {
                    let line = 0.25 + (x - 5.0) / 2.5 * (0.5625 - 0.25);
                    crest = crest.max(line - a.position.z);
                }
            }
        }
        // Bolts and overlaps stand out a little.
        assert!((CREST - 0.002..CREST + 0.02).contains(&crest), "{crest}");
    }

    #[test]
    fn a_track_without_rules_has_no_rails() {
        assert!(rules("no such track").is_empty());
        let rules = rules("magione");
        assert_eq!(rules.len(), 1);
        assert!(rules[0].has("guardrails") && !rules[0].has("Trees"));
        assert_eq!(rules[0].version((0.0, 100.0)), Some(Version::Near));
        assert_eq!(rules[0].version((0.0, 0.0)), None);
    }
}
