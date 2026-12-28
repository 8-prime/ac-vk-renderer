//! The lamps of cars and tracks.
//!
//! A car's lamps are where its file has their glass. Tracks do not say where theirs are: garages get lamps below
//! their roofs, and a file of rules may ask for masts beside the track.

use std::f32::consts::TAU;
use std::ops::Range;

use acvk_renderer::scene::{Beam, Lamp, Lens, Material, Mesh, ModelData, Node, Vertex};
use glam::{Mat4, Vec2, Vec3};

use crate::ai_line::AiLine;
use crate::ini;
use crate::plants::cards::track_file;

/// What a mesh of a car shines like, by the names that AC's cars use. The glass around it is another mesh.
pub(crate) fn lens(mesh: &str) -> Option<Lens> {
    let name = mesh.to_uppercase();
    if !name.contains("LIGHT") {
        return None;
    }
    let has = |parts: &[&str]| parts.iter().any(|part| name.contains(part));
    if has(&["BRAKE", "STOP"]) {
        Some(Lens::BrakeLight)
    } else if has(&["DASH"]) {
        Some(Lens::Dashboard)
    } else if has(&["FRONT", "HEAD"]) {
        Some(Lens::Headlight)
    } else if has(&["REAR", "TAIL", "POSITION"]) {
        Some(Lens::TailLight)
    } else {
        None
    }
}

/// Where a car has its lamps, in its own space, which has +z ahead.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CarLamps {
    pub front: Vec<Vec3>,
    pub rear: Vec<Vec3>,
    pub brake: Vec<Vec3>,
}

impl CarLamps {
    /// From the meshes that shine. Those on the left and on the right are one lamp each.
    pub fn find(car: &ModelData) -> Self {
        // The light starts at the ends of the car, so that the bumpers do not stand in its way.
        let solid = Solid::new(car);
        let ends = solid.meshes.iter();
        let ends = ends.fold((f32::MAX, f32::MIN), |(low, high), (_, from, to, _)| {
            (low.min(from.z), high.max(to.z))
        });
        let place = |lens, end| {
            let mut sides = [(Vec3::MAX, Vec3::MIN); 2];
            let meshes = car.meshes.iter();
            let shining =
                |mesh: &&Mesh| !mesh.hidden && car.materials[mesh.material].lens == Some(lens);
            for mesh in meshes.filter(shining) {
                let mut to_car = Mat4::IDENTITY;
                let mut node = Some(mesh.node);
                while let Some(i) = node {
                    to_car = car.nodes[i].transform * to_car;
                    node = car.nodes[i].parent;
                }
                for i in &car.indices[mesh.index_range()] {
                    let vertex = &car.vertices[(mesh.first_vertex + i) as usize];
                    let at = to_car.transform_point3(vertex.position);
                    let (low, high) = &mut sides[usize::from(at.x > 0.0)];
                    (*low, *high) = (low.min(at), high.max(at));
                }
            }
            let found = sides.iter().filter(|(low, high)| low.x <= high.x);
            found
                .map(|(low, high)| ((low + high) / 2.0).with_z(end))
                .collect()
        };
        Self {
            front: place(Lens::Headlight, ends.1),
            rear: place(Lens::TailLight, ends.0),
            brake: place(Lens::BrakeLight, ends.0),
        }
    }

    /// The light of a car that stands at `body`.
    pub fn lamps(&self, body: &Mat4, headlights: bool, brakes: bool) -> Vec<Lamp> {
        let ahead = body.transform_vector3(Vec3::Z).normalize_or(Vec3::Z);
        let up = body.transform_vector3(Vec3::Y).normalize_or(Vec3::Y);
        let lamp = |place: &Vec3, out: f32, color, reach, beam| Lamp {
            position: body.transform_point3(*place) + ahead * out,
            direction: ahead * out.signum() - up * 0.008,
            color,
            reach,
            beam,
            shadows: beam == Beam::Low,
            fixed: false,
            indoors: true,
        };
        let mut lamps = Vec::new();
        if headlights {
            let front = self.front.iter();
            let color = Vec3::new(4.9, 4.7, 4.25);
            lamps.extend(front.map(|place| lamp(place, 0.02, color, 160.0, Beam::Low)));
        }
        let behind = Beam::Cone {
            bright: 0.6,
            dark: 1.45,
        };
        let red = Vec3::new(1.0, 0.05, 0.02);
        if headlights {
            let rear = self.rear.iter();
            lamps.extend(rear.map(|place| lamp(place, -0.05, red * 1.5e-3, 6.0, behind)));
        }
        if brakes {
            let brake = self.brake.iter();
            lamps.extend(brake.map(|place| lamp(place, -0.05, red * 8e-3, 12.0, behind)));
        }
        lamps
    }
}

/// How a track wants its masts, in metres.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MastRule {
    spacing: f32,
    /// From the edge of the track.
    beside: (f32, f32),
    height: f32,
}

pub(crate) fn rules(track: &str) -> Vec<MastRule> {
    let text = track_file(track).unwrap_or_default();
    let sections = ini::parse(&text);
    let rule = |section: &ini::Section| {
        let number = |key| section.get(key)?.parse::<f32>().ok();
        let (from, to) = section.get("BESIDE")?.split_once(',')?;
        Some(MastRule {
            spacing: number("SPACING")?.max(5.0),
            beside: (from.trim().parse().ok()?, to.trim().parse().ok()?),
            height: number("HEIGHT")?,
        })
    };
    let masts = sections.iter().filter(|s| s.name.starts_with("MASTS_"));
    masts.filter_map(rule).collect()
}

/// Triangles of a model in the world, for simple questions about single places.
struct Solid<'a> {
    model: &'a ModelData<'a>,
    /// The way to the world, the corners in the world and the index of each mesh.
    meshes: Vec<(Mat4, Vec3, Vec3, usize)>,
}

impl<'a> Solid<'a> {
    fn new(model: &'a ModelData) -> Self {
        let mut to_world: Vec<Mat4> = Vec::new();
        for node in &model.nodes {
            let parent = node
                .parent
                .map_or(Mat4::IDENTITY, |parent| to_world[parent]);
            to_world.push(parent * node.transform);
        }
        let meshes = model.meshes.iter().enumerate();
        let meshes = meshes.filter(|(_, mesh)| !mesh.hidden).map(|(i, mesh)| {
            let to_world = to_world[mesh.node];
            let places = model.indices[mesh.index_range()].iter();
            let places = places.map(|i| {
                let vertex = &model.vertices[(mesh.first_vertex + i) as usize];
                to_world.transform_point3(vertex.position)
            });
            let (low, high) = places.fold((Vec3::MAX, Vec3::MIN), |(low, high), place| {
                (low.min(place), high.max(place))
            });
            (to_world, low, high, i)
        });
        Self {
            meshes: meshes.collect(),
            model,
        }
    }

    /// The triangles whose boxes touch a box.
    fn near(&self, low: Vec3, high: Vec3) -> Vec<[Vec3; 3]> {
        let mut found = Vec::new();
        for (to_world, mesh_low, mesh_high, i) in &self.meshes {
            if mesh_low.cmpgt(high).any() || mesh_high.cmplt(low).any() {
                continue;
            }
            let mesh = &self.model.meshes[*i];
            for triangle in self.model.indices[mesh.index_range()].as_chunks::<3>().0 {
                let corners = triangle.map(|i| {
                    let vertex = &self.model.vertices[(mesh.first_vertex + i) as usize];
                    to_world.transform_point3(vertex.position)
                });
                let [a, b, c] = corners;
                if a.min(b).min(c).cmple(high).all() && a.max(b).max(c).cmpge(low).all() {
                    found.push(corners);
                }
            }
        }
        found
    }
}

/// The height of a triangle at a place, seen from above.
fn height(triangle: &[Vec3; 3], at: Vec2) -> Option<f32> {
    let flat = triangle.map(|corner| Vec2::new(corner.x, corner.z) - at);
    let [a, b, c] = flat;
    let parts = [b.perp_dot(c), c.perp_dot(a), a.perp_dot(b)];
    let sum: f32 = parts.iter().sum();
    let inside = parts.iter().all(|part| part * sum >= 0.0) && sum.abs() > 1e-9;
    inside.then(|| {
        let heights = parts
            .iter()
            .zip(triangle)
            .map(|(part, corner)| part * corner.y);
        heights.sum::<f32>() / sum
    })
}

/// The masts beside a track: where each of them stands, with +z towards the track.
pub(crate) fn place_masts(
    rule: &MastRule,
    line: &AiLine,
    model: &ModelData,
    trees: &[Vec3],
) -> Vec<Mat4> {
    let solid = Solid::new(model);
    let count = (line.length() / rule.spacing).round().max(1.0) as usize;
    let step = line.length() / count as f32;
    // Every other place on the track, so that no mast stands on another part of it.
    let track: Vec<_> = (0..(line.length() / 4.0) as usize)
        .map(|i| line.at(i as f32 * 4.0))
        .collect();
    let mut masts = Vec::new();
    for i in 0..count {
        let distance = i as f32 * step;
        // A bit further along the track if there is no room.
        let tries = [0.0, 6.0, -6.0, 12.0, -12.0].iter().flat_map(|along| {
            let sides = if i % 2 == 0 { [1.0, -1.0] } else { [-1.0, 1.0] };
            sides.map(|side| (distance + along, side))
        });
        let found = tries.into_iter().find_map(|(distance, side)| {
            let middle = line.at(distance);
            let ahead = (line.at(distance + 2.0) - line.at(distance - 2.0)).with_y(0.0);
            let left = Vec3::new(ahead.z, 0.0, -ahead.x).normalize_or(Vec3::X);
            let (to_left, to_right) = line.sides(distance);
            let edge = if side > 0.0 { to_left } else { to_right };
            let steps = ((rule.beside.1 - rule.beside.0) / 1.5) as usize;
            (0..=steps).find_map(|step| {
                let out = edge + rule.beside.0 + step as f32 * 1.5;
                let foot = stand(&solid, middle + left * side * out, rule.height)?;
                let flat = |a: Vec3, b: Vec3| (a - b).with_y(0.0).length();
                let free = track.iter().all(|other| flat(*other, foot) > out.min(12.0))
                    && trees.iter().all(|tree| flat(*tree, foot) > 3.0);
                let to_track = -left * side;
                free.then(|| {
                    Mat4::from_translation(foot)
                        * Mat4::from_rotation_y(to_track.x.atan2(to_track.z))
                })
            })
        });
        masts.extend(found);
    }
    masts
}

/// The ground at a place, if something as high as that can stand there.
fn stand(solid: &Solid, place: Vec3, high: f32) -> Option<Vec3> {
    let around = Vec3::new(0.5, 0.0, 0.5);
    let near = solid.near(
        place - around - Vec3::Y * 4.0,
        place + around + Vec3::Y * (high + 4.0),
    );
    let at = Vec2::new(place.x, place.z);
    let heights: Vec<f32> = near.iter().filter_map(|t| height(t, at)).collect();
    let ground = heights
        .iter()
        .copied()
        .filter(|y| (y - place.y).abs() < 4.0);
    let ground = ground.max_by(f32::total_cmp)?;
    let covered = heights.iter().any(|y| *y > ground + 0.2);
    // Walls, rails and fences. The ground itself may slope.
    let blocked = near.iter().any(|[a, b, c]| {
        let normal = (*b - *a).cross(*c - *a).normalize_or_zero();
        normal.y.abs() < 0.7 && a.max(*b).max(*c).y > ground + 0.4
    });
    (!covered && !blocked).then_some(place.with_y(ground))
}

/// Half the distance between the two lamps of a mast.
const APART: f32 = 0.45;

/// The light of a mast that stands at `foot`.
pub(crate) fn mast_lamps(rule: &MastRule, foot: &Mat4) -> impl Iterator<Item = Lamp> {
    let (height, foot) = (rule.height, *foot);
    [-1.0, 1.0].into_iter().map(move |side| {
        let from = Vec3::new(side * APART, height, 0.35);
        // Along the track, so that the light of all masts together is even.
        let to = Vec3::new(side * rule_reach(height), 0.0, 11.0);
        Lamp {
            position: foot.transform_point3(from),
            direction: foot.transform_vector3(to - from),
            color: Vec3::new(1.9, 1.85, 1.75),
            reach: 5.0 * height,
            beam: Beam::Cone {
                bright: 0.35,
                dark: 0.95,
            },
            shadows: true,
            fixed: true,
            indoors: false,
        }
    })
}

/// How far along the track a lamp points.
fn rule_reach(height: f32) -> f32 {
    0.9 * height
}

/// Lamps below roofs that are over places where cars stand.
pub(crate) fn garage_lamps(places: &[Vec3], model: &ModelData) -> Vec<Lamp> {
    let solid = Solid::new(model);
    let lamp = |place: &Vec3| {
        const HIGHEST: f32 = 7.0;
        // Cars stop in front of the garages, whose roofs begin some metres further on.
        let ways = [Vec3::X, Vec3::Z, -Vec3::X, -Vec3::Z];
        let around = [4.0, 6.0]
            .into_iter()
            .flat_map(|far| ways.map(|way| way * far));
        let mut tries = std::iter::once(Vec3::ZERO).chain(around);
        tries.find_map(|way| below_roof(&solid, *place + way, HIGHEST))
    };
    places.iter().filter_map(lamp).collect()
}

fn below_roof(solid: &Solid, place: Vec3, highest: f32) -> Option<Lamp> {
    let near = solid.near(place + Vec3::Y * 2.0, place + Vec3::Y * highest);
    let at = Vec2::new(place.x, place.z);
    let heights = near.iter().filter_map(|t| height(t, at));
    let roof = heights
        .filter(|y| (place.y + 2.0..place.y + highest).contains(y))
        .min_by(f32::total_cmp)?;
    Some(Lamp {
        position: place.with_y(roof - 0.15),
        direction: -Vec3::Y,
        color: Vec3::new(0.11, 0.115, 0.12),
        reach: 12.0,
        beam: Beam::Cone {
            bright: 0.8,
            dark: 1.45,
        },
        shadows: false,
        fixed: true,
        indoors: true,
    })
}

/// A steel mast of a height, with two lamps. It stands at the origin and shines towards +z.
pub(crate) fn mast(rule: &MastRule) -> ModelData<'static> {
    let steel = Material {
        color: 0.45,
        metallic: 0.8,
        roughness: 0.5,
        ..Default::default()
    };
    let glass = Material {
        color: 0.8,
        roughness: 0.2,
        lens: Some(Lens::Floodlight),
        ..Default::default()
    };
    let mut data = ModelData {
        nodes: vec![Node {
            name: "mast".into(),
            parent: None,
            transform: Mat4::IDENTITY,
        }],
        materials: vec![steel, glass],
        ..Default::default()
    };
    let height = rule.height;
    // The pole gets thinner.
    const AROUND: u32 = 10;
    for (radius, y) in [(0.14, -0.5), (0.07, height + 0.25)] {
        for i in 0..=AROUND {
            let (z, x) = (i as f32 / AROUND as f32 * TAU).sin_cos();
            let normal = Vec3::new(x, 0.0, z);
            data.vertices
                .push(vertex(normal * radius + Vec3::Y * y, normal));
        }
    }
    let row = AROUND + 1;
    for i in 0..AROUND {
        data.indices
            .extend([i, i + row, i + 1, i + 1, i + row, i + row + 1]);
    }
    // The beam that carries the lamps, and their housings, tilted towards the ground.
    cuboid(
        &mut data,
        &Mat4::from_translation(Vec3::Y * height),
        Vec3::new(0.8, 0.04, 0.04),
    );
    let tilt = |side: f32| {
        Mat4::from_translation(Vec3::new(side * APART, height, 0.18)) * Mat4::from_rotation_x(0.8)
    };
    for side in [-1.0, 1.0] {
        cuboid(&mut data, &tilt(side), Vec3::new(0.3, 0.22, 0.09));
    }
    let steel = 0..data.indices.len() as u32;
    for side in [-1.0, 1.0] {
        let first = data.vertices.len() as u32;
        for (x, y) in [(-0.26, 0.18), (-0.26, -0.18), (0.26, -0.18), (0.26, 0.18)] {
            let place = tilt(side).transform_point3(Vec3::new(x, y, 0.095));
            let normal = tilt(side).transform_vector3(Vec3::Z);
            data.vertices.push(vertex(place, normal));
        }
        data.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
    }
    let glass = steel.end..data.indices.len() as u32;
    for (material, range) in [steel, glass].into_iter().enumerate() {
        data.meshes.push(part(material, range));
    }
    data
}

fn part(material: usize, indices: Range<u32>) -> Mesh {
    Mesh {
        hidden: false,
        node: 0,
        material,
        first_index: indices.start,
        index_count: indices.end - indices.start,
        first_vertex: 0,
        // The lamps are at its top, and would shine on nothing but the mast.
        cast_shadows: false,
        distances: (0.0, f32::INFINITY),
        lods: Vec::new(),
    }
}

fn vertex(position: Vec3, normal: Vec3) -> Vertex {
    Vertex {
        position,
        normal,
        uv: Vec2::ZERO,
        tangent: Vec3::ZERO,
        sway: Default::default(),
    }
}

fn cuboid(data: &mut ModelData, place: &Mat4, half_size: Vec3) {
    for axis in 0..3 {
        for side in [-1.0, 1.0] {
            let mut normal = Vec3::ZERO;
            normal[axis] = side;
            let mut u = Vec3::ZERO;
            u[(axis + 1) % 3] = 1.0;
            let v = normal.cross(u);
            let first = data.vertices.len() as u32;
            for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let corner = (normal + u * a + v * b) * half_size;
                data.vertices.push(vertex(
                    place.transform_point3(corner),
                    place.transform_vector3(normal),
                ));
            }
            data.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lamps_are_known_by_their_names() {
        assert_eq!(lens("LIGHT_FRONT"), Some(Lens::Headlight));
        assert_eq!(lens("FRONT_LIGHT_POSITION"), Some(Lens::Headlight));
        assert_eq!(lens("LIGHT_REAR"), Some(Lens::TailLight));
        assert_eq!(lens("Light_Brake_L"), Some(Lens::BrakeLight));
        assert_eq!(lens("SHIFT_UP_LIGHT"), None);
        assert_eq!(lens("FRONT_BUMPER"), None);
    }

    #[test]
    fn heights_are_found_inside_of_triangles_only() {
        let triangle = [
            Vec3::new(0., 1., 0.),
            Vec3::new(4., 1., 0.),
            Vec3::new(0., 3., 4.),
        ];
        let found = height(&triangle, Vec2::new(1., 1.)).unwrap();
        assert!((found - 1.5).abs() < 1e-5);
        assert_eq!(height(&triangle, Vec2::new(3., 3.)), None);
    }

    #[test]
    fn masts_face_outwards() {
        let mast = mast(&MastRule {
            spacing: 40.,
            beside: (5., 9.),
            height: 12.,
        });
        // The normals agree with the order of the corners.
        for triangle in mast.indices.as_chunks::<3>().0 {
            let [a, b, c] = triangle.map(|i| mast.vertices[i as usize]);
            let normal = (b.position - a.position).cross(c.position - a.position);
            assert!(normal.dot(a.normal) > 0.0, "{a:?}");
        }
    }
}
