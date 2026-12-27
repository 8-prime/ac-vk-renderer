//! Bakes the light volume of a track.

use std::collections::HashMap;
use std::time::Instant;

use acvk_renderer::LightVolume;
use acvk_renderer::scene::ModelData;
use acvk_renderer::volume::{Patch, RAYS, ray_directions, sun_directions};
use glam::{IVec3, Mat4, UVec3, Vec2, Vec3, Vec4};

use super::bvh::Triangle;
use super::solid::{Builder, Solid};
use super::{Digest, cache, parallel};

/// The volume ends so far from the line that cars drive, in metres.
const REACH: f32 = 80.0;
/// From here on it turns into an open field.
const FADE: f32 = 55.0;
/// Not higher over the lowest ground than this.
const HIGHEST: f32 = 24.0;
/// Room below and above surfaces. Points below a surface are filled from those above.
const BELOW: f32 = 0.6;
const ABOVE: f32 = 1.5;
/// Things further away than this do not matter.
const FAR: f32 = 800.0;
/// The size of patches, and that of patches that are far from the point which sees them or that consist of leaves.
const PATCH: [f32; 2] = [2.5, 10.0];
const FAR_PATCH: f32 = 50.0;
/// From this share of rays on that see the wrong side of walls, a point is inside of something.
const INSIDE: f32 = 0.12;

const EDGE: i32 = LightVolume::OPEN_EDGE as i32;
const STEPS: i32 = EDGE - 1;

/// Lines with more places than this belong to tracks that may be too large. That is found out before the leaves of a
/// whole forest are looked at.
const LONG: usize = 4000;
/// Models at more places than this only count where they are close to the line.
const MANY: usize = 300;

/// Two crossed cards for each place of a model, that need no more bricks than the model itself.
fn stand_ins(model: &ModelData, roots: &[Mat4], triangles: &mut Vec<Triangle>) {
    let start = (Vec3::MAX, Vec3::MIN);
    let (low, high) = model.leaves.iter().fold(start, |(low, high), leaf| {
        (low.min(leaf.position), high.max(leaf.position))
    });
    if low.x > high.x {
        return;
    }
    let wide = 0.35 * (high.x - low.x).min(high.z - low.z);
    for root in roots {
        for side in [Vec3::X, Vec3::Z] {
            let corner =
                |across: f32, y: f32| root.transform_point3(side * across * wide + Vec3::Y * y);
            let [a, b, c, d] = [(-1.0, 0.0), (1.0, 0.0), (1.0, high.y), (-1.0, high.y)]
                .map(|(across, y)| corner(across, y));
            triangles.push(Triangle::new([a, b, c], 0));
            triangles.push(Triangle::new([a, c, d], 0));
        }
    }
}

fn too_large(bricks: usize) -> String {
    format!("no light volume, as one with {bricks} bricks is too large")
}

/// Models with all the places where they stand, and places along the track's line. Returns nothing if there is
/// no line, and lines for a log. `name` is that of the file that keeps the result.
pub fn light_volume(
    name: &str,
    models: &[(&ModelData, &[Mat4])],
    line: &[Vec3],
) -> (Option<LightVolume>, Vec<String>) {
    if line.is_empty() {
        return (
            None,
            vec!["no light volume, as the track has no line".into()],
        );
    }
    let start = Instant::now();
    let near = Line::new(line);
    let mut builder = Builder::default();
    for (i, (model, roots)) in models.iter().enumerate() {
        // A forest has more trees than are worth a look. Those that are far away change little.
        if roots.len() > MANY {
            let close = |root: &&Mat4| near.distance(root.w_axis.truncate()) < REACH;
            let close: Vec<_> = roots.iter().filter(close).copied().collect();
            builder.add(model, &close);
        } else {
            builder.add(model, roots);
        }
        if i == 0 && line.len() > LONG {
            let mut triangles = builder.triangles().to_vec();
            for (model, roots) in &models[1..] {
                stand_ins(model, roots, &mut triangles);
            }
            let count = bricks(&triangles, &near).len();
            if count > LightVolume::MAX_BRICKS {
                return (None, vec![too_large(count)]);
            }
        }
    }
    let mut digest = Digest::new();
    builder.digest(&mut digest);
    builder.digest_colors(&mut digest);
    line.iter().for_each(|place| digest.add_vector(*place));
    let cached = cache::load(name, &digest).and_then(|data| cache::from_bytes(&data));
    // Earlier versions also kept volumes that are too large.
    if let Some(volume) = cached.filter(|v| v.brick_count() <= LightVolume::MAX_BRICKS) {
        let log = format!(
            "light volume with {} bricks from the cache in {} ms",
            volume.brick_count(),
            start.elapsed().as_millis()
        );
        return (Some(volume), vec![log]);
    }
    let volume = match bake(builder, line) {
        Ok(volume) => volume,
        Err(error) => return (None, vec![error]),
    };
    let mut log = vec![format!(
        "light volume with {} bricks, {} points and {} patches made in {} ms",
        volume.brick_count(),
        volume.rays.len(),
        volume.patches.len(),
        start.elapsed().as_millis()
    )];
    log.push(
        match cache::store(name, &digest, &cache::to_bytes(&volume)) {
            Ok(path) => format!("light volume kept in {}", path.display()),
            Err(error) => format!("light volume not kept: {error}"),
        },
    );
    (Some(volume), log)
}

/// Tells how far places are from the line, as seen from above.
struct Line<'a> {
    cells: HashMap<(i32, i32), Vec<&'a Vec3>>,
}

impl<'a> Line<'a> {
    fn new(line: &'a [Vec3]) -> Self {
        let mut cells = HashMap::<_, Vec<_>>::new();
        for place in line {
            cells.entry(Self::cell(*place)).or_default().push(place);
        }
        Self { cells }
    }

    fn cell(place: Vec3) -> (i32, i32) {
        let cell = (place / REACH).floor().as_ivec3();
        (cell.x, cell.z)
    }

    /// Up to `REACH`.
    fn distance(&self, place: Vec3) -> f32 {
        let (x, z) = Self::cell(place);
        let near = (-1..=1).flat_map(|i| (-1..=1).map(move |j| (x + i, z + j)));
        let near = near.filter_map(|cell| self.cells.get(&cell)).flatten();
        let flat = |p: Vec3| Vec2::new(p.x, p.z);
        near.map(|p| flat(**p).distance(flat(place)))
            .fold(REACH, f32::min)
    }

    /// How much a place belongs to the open field.
    fn faded(&self, place: Vec3) -> f32 {
        let t = ((self.distance(place) - FADE) / (REACH - 12.0 - FADE)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

/// Fails for the longest tracks, before the part that takes long. They only look flatter without a volume.
pub(super) fn bake(builder: Builder, line: &[Vec3]) -> Result<LightVolume, String> {
    let near = Line::new(line);
    let bricks = bricks(builder.triangles(), &near);
    if bricks.len() > LightVolume::MAX_BRICKS {
        return Err(too_large(bricks.len()));
    }
    let solid = builder.build();
    let lattice = Lattice::new(&bricks);
    let seen = look_around(&solid, &lattice);
    Ok(fill(&lattice, seen, &bricks, &near, &solid))
}

/// The cells that need bricks, in the order of the volume's cells.
fn bricks(triangles: &[Triangle], line: &Line) -> Vec<IVec3> {
    let size = LightVolume::BRICK;
    // The lowest and highest surface in each column of cells.
    let mut columns = HashMap::<(i32, i32), (f32, f32)>::new();
    let mut known = HashMap::<(i32, i32), bool>::new();
    for triangle in triangles {
        let corners = triangle.corners();
        let low = corners[0].min(corners[1]).min(corners[2]);
        let high = corners[0].max(corners[1]).max(corners[2]);
        let first = (low / size).floor().as_ivec3();
        let last = (high / size).floor().as_ivec3();
        for z in first.z..=last.z {
            for x in first.x..=last.x {
                let used = *known.entry((x, z)).or_insert_with(|| {
                    let middle = (Vec3::new(x as f32, 0.0, z as f32) + 0.5) * size;
                    line.distance(middle) < REACH
                });
                if !used {
                    continue;
                }
                let inside = if first.x == last.x && first.z == last.z {
                    Some((low.y, high.y))
                } else {
                    heights(corners, Vec2::new(x as f32, z as f32) * size.x, size.x)
                };
                if let Some((low, high)) = inside {
                    let column = columns.entry((x, z)).or_insert((f32::MAX, f32::MIN));
                    *column = (column.0.min(low), column.1.max(high));
                }
            }
        }
    }
    let mut bricks: Vec<_> = columns
        .into_iter()
        .flat_map(|((x, z), (low, high))| {
            let high = high.min(low + HIGHEST) + ABOVE;
            let level = |y: f32| (y / size.y).floor() as i32;
            (level(low - BELOW)..=level(high)).map(move |y| IVec3::new(x, y, z))
        })
        .collect();
    bricks.sort_unstable_by_key(|b| (b.z, b.y, b.x));
    bricks
}

/// The lowest and highest point of the part of a triangle that is in a square, as seen from above.
fn heights(corners: [Vec3; 3], corner: Vec2, size: f32) -> Option<(f32, f32)> {
    let mut points = corners.to_vec();
    for (axis, limit, side) in [
        (0, corner.x, 1.0),
        (0, corner.x + size, -1.0),
        (2, corner.y, 1.0),
        (2, corner.y + size, -1.0),
    ] {
        let mut kept = Vec::with_capacity(points.len() + 1);
        for (i, a) in points.iter().enumerate() {
            let b = points[(i + 1) % points.len()];
            let (in_a, in_b) = ((a[axis] - limit) * side, (b[axis] - limit) * side);
            if in_a >= 0.0 {
                kept.push(*a);
            }
            if (in_a >= 0.0) != (in_b >= 0.0) {
                kept.push(a.lerp(b, in_a / (in_a - in_b)));
            }
        }
        points = kept;
    }
    let y = |f: fn(f32, f32) -> f32| points.iter().map(|p| p.y).reduce(f);
    Some((y(f32::min)?, y(f32::max)?))
}

/// All points of all bricks, each only once.
struct Lattice {
    points: Vec<IVec3>,
    numbers: HashMap<IVec3, u32>,
}

impl Lattice {
    fn new(bricks: &[IVec3]) -> Self {
        let mut lattice = Self {
            points: Vec::new(),
            numbers: HashMap::new(),
        };
        for brick in bricks {
            for point in in_brick(EDGE) {
                let point = *brick * STEPS + point;
                lattice.numbers.entry(point).or_insert_with(|| {
                    lattice.points.push(point);
                    lattice.points.len() as u32 - 1
                });
            }
        }
        lattice
    }

    fn place(point: IVec3) -> Vec3 {
        point.as_vec3() / STEPS as f32 * LightVolume::BRICK
    }

    /// Those that also have rays.
    fn has_rays(point: IVec3) -> bool {
        point % 2 == IVec3::ZERO
    }
}

/// The points of a brick with so many along each edge, along x first, then y, then z.
fn in_brick(edge: i32) -> impl Iterator<Item = IVec3> {
    (0..edge.pow(3)).map(move |i| IVec3::new(i % edge, i / edge % edge, i / (edge * edge)))
}

/// What a point sees.
#[derive(Clone, Copy)]
struct Seen {
    /// As in `LightVolume::open`, but with the value at the end.
    open: Vec4,
    /// Not inside of anything.
    valid: bool,
    /// An index of rays, or `NONE`.
    rays: u32,
}

struct Patches {
    known: HashMap<(IVec3, u32), u32>,
    sums: Vec<Sum>,
}

/// To find the mean of the hits on a patch.
#[derive(Clone, Copy)]
struct Sum {
    key: (IVec3, u32),
    /// Of one of the hits, as the mean might be below the surface.
    place: Vec3,
    normal: Vec3,
    color: Vec3,
    count: f32,
}

impl Patches {
    fn new() -> Self {
        Self {
            known: HashMap::new(),
            sums: Vec::new(),
        }
    }

    fn add(&mut self, new: Sum) -> u32 {
        let next = self.sums.len() as u32;
        let number = *self.known.entry(new.key).or_insert(next);
        if number == next {
            self.sums.push(new);
        } else {
            let sum = &mut self.sums[number as usize];
            sum.normal += new.normal;
            sum.color += new.color;
            sum.count += new.count;
        }
        number
    }
}

type Rays = Vec<[u32; RAYS]>;

fn look_around(solid: &Solid, lattice: &Lattice) -> (Vec<Seen>, Rays, Patches) {
    let directions = ray_directions();
    // So that an open field is exactly that.
    let open_sum = directions.iter().filter(|d| d.y > 0.0);
    let open_sum: f32 = open_sum.map(|d| 2.0 * d.y).sum();
    let parts = parallel(lattice.points.len(), 1 << 12, |range| {
        let mut seen = Vec::with_capacity(range.len());
        let mut rays = Rays::new();
        let mut patches = Patches::new();
        for i in range {
            let point = lattice.points[i];
            let from = Lattice::place(point);
            let mut open = Vec4::ZERO;
            let mut inside = 0;
            let mut hits = [LightVolume::SKY; RAYS];
            for (j, direction) in directions.iter().enumerate() {
                let ray = (i * RAYS + j) as u32;
                let Some(hit) = solid.hit(from, *direction, FAR, ray) else {
                    if direction.y > 0.0 {
                        open += (*direction / open_sum).extend(1.0 / RAYS as f32);
                    } else {
                        hits[j] = LightVolume::LAND;
                    }
                    continue;
                };
                inside += u32::from(solid.started_inside(&hit));
                if Lattice::has_rays(point) {
                    let far = hit.distance > FAR_PATCH || solid.is_leaf(&hit);
                    let size = PATCH[usize::from(far)];
                    let place = from + *direction * hit.distance;
                    let normal = solid.normal(&hit);
                    let axis = normal.abs().max_position() as u32;
                    let way = 2 * axis + u32::from(normal[axis as usize] > 0.0);
                    hits[j] = patches.add(Sum {
                        key: ((place / size).floor().as_ivec3(), way + 6 * u32::from(far)),
                        place,
                        normal,
                        color: solid.color(&hit),
                        count: 1.0,
                    });
                }
            }
            let mut entry = Seen {
                open,
                valid: inside as f32 <= INSIDE * RAYS as f32,
                rays: LightVolume::NONE,
            };
            if Lattice::has_rays(point) {
                entry.rays = rays.len() as u32;
                rays.push(hits);
            }
            seen.push(entry);
        }
        (seen, rays, patches)
    });
    let mut all = (Vec::new(), Rays::new(), Patches::new());
    for (seen, rays, patches) in parts {
        let numbers: Vec<_> = patches.sums.iter().map(|sum| all.2.add(*sum)).collect();
        let first = all.1.len() as u32;
        all.0.extend(seen.into_iter().map(|mut seen| {
            if seen.rays != LightVolume::NONE {
                seen.rays += first;
            }
            seen
        }));
        all.1.extend(rays.into_iter().map(|rays| {
            rays.map(|hit| match hit {
                LightVolume::SKY | LightVolume::LAND => hit,
                patch => numbers[patch as usize],
            })
        }));
    }
    all
}

/// Neighbours of a point, the closest first and those above before the others.
fn neighbours() -> Vec<IVec3> {
    let mut all: Vec<_> = in_brick(3)
        .map(|i| i - 1)
        .filter(|i| *i != IVec3::ZERO)
        .collect();
    all.sort_by_key(|i| (i.length_squared(), -i.y));
    all
}

/// Gives points inside of things what those outside see, and puts everything together.
fn fill(
    lattice: &Lattice,
    (mut seen, mut rays, patches): (Vec<Seen>, Rays, Patches),
    bricks: &[IVec3],
    line: &Line,
    solid: &Solid,
) -> LightVolume {
    /// Points that are deeper inside of things than so many steps are never used.
    const ROUNDS: usize = 3;
    let neighbours = neighbours();
    for round in 0..ROUNDS {
        let before = seen.clone();
        for (i, point) in lattice.points.iter().enumerate() {
            if before[i].valid {
                continue;
            }
            let near = |step: i32| {
                let near = neighbours.iter().filter_map(move |n| {
                    let number = *lattice.numbers.get(&(*point + *n * step))?;
                    Some((number as usize, *n))
                });
                near.filter(|(number, _)| before[*number].valid)
            };
            let (sum, weight) = near(1).fold((Vec4::ZERO, 0.0), |(sum, all), (number, n)| {
                let weight = 1.0 / n.length_squared() as f32;
                (sum + before[number].open * weight, all + weight)
            });
            let found_open = weight > 0.0;
            if found_open {
                seen[i].open = sum / weight;
            }
            // Those with rays are two steps apart. This looks once more in the first round.
            let mut found_rays = !Lattice::has_rays(*point);
            if !found_rays && let Some((number, _)) = near(2).next() {
                rays[seen[i].rays as usize] = rays[before[number].rays as usize];
                found_rays = true;
            }
            seen[i].valid = (found_open && found_rays) || round + 1 == ROUNDS;
        }
    }

    let open_field = Vec4::new(0.0, 0.5, 0.0, 0.5);
    let mut volume = LightVolume::default();
    let low = bricks
        .iter()
        .copied()
        .reduce(IVec3::min)
        .unwrap_or_default();
    let high = bricks
        .iter()
        .copied()
        .reduce(IVec3::max)
        .unwrap_or_default();
    if !bricks.is_empty() {
        volume.corner = low.as_vec3() * LightVolume::BRICK;
        volume.cells = (high - low + 1).as_uvec3();
        volume.bricks = vec![LightVolume::NONE; volume.cells.element_product() as usize];
    }
    // For patches that are far from all points.
    let nowhere = rays.len() as u32;
    rays.push([LightVolume::SKY; RAYS]);
    volume.faded = vec![1.0; rays.len()];
    for (number, brick) in (0..).zip(bricks) {
        let UVec3 { x, y, z } = (brick - low).as_uvec3();
        let cell = (z * volume.cells.y + y) * volume.cells.x + x;
        volume.bricks[cell as usize] = number;
        for point in in_brick(EDGE) {
            let point = *brick * STEPS + point;
            let seen = &seen[lattice.numbers[&point] as usize];
            let faded = line.faded(Lattice::place(point));
            let open = seen.open.lerp(open_field, faded);
            let change = |x: f32| (x * 254.0 + 128.0).round().clamp(1.0, 255.0) as u8;
            let value = (open.w * 255.0).round().clamp(0.0, 255.0) as u8;
            volume
                .open
                .push([value, change(open.x), change(open.y), change(open.z)]);
        }
        for point in in_brick(LightVolume::LIGHT_EDGE as i32) {
            let point = *brick * STEPS + point * 2;
            let number = seen[lattice.numbers[&point] as usize].rays;
            volume.points.push(number);
            volume.faded[number as usize] = line.faded(Lattice::place(point));
        }
    }
    volume.rays = rays;

    // Which suns reach the patches.
    let suns = sun_directions();
    let patches = &patches.sums;
    let finished = parallel(patches.len(), 1 << 10, |range| {
        let finish = |i: usize| {
            let sum = &patches[i];
            let normal = sum.normal.normalize_or(Vec3::Y);
            let from = sum.place + normal * 0.05;
            let mut sun = [0_u32; 2];
            for (bit, direction) in suns.iter().enumerate() {
                let ray = (i * RAYS + bit) as u32;
                if direction.dot(normal) > 0.0 && !solid.blocked(from, *direction, FAR, ray) {
                    sun[bit / 32] |= 1 << (bit % 32);
                }
            }
            // The closest point with rays, in the air before the patch.
            let step = LightVolume::BRICK * 2.0 / STEPS as f32;
            let near = ((sum.place + normal * step * 0.5) / step)
                .round()
                .as_ivec3()
                * 2;
            let around = std::iter::once(IVec3::ZERO).chain(neighbours.iter().copied());
            let mut around = around.filter_map(|n| lattice.numbers.get(&(near + n * 2)));
            let point = around.next().map(|number| seen[*number as usize].rays);
            Patch {
                normal,
                color: sum.color / sum.count,
                sun,
                point: point.unwrap_or(nowhere),
            }
        };
        range.map(finish).collect::<Vec<_>>()
    });
    volume.patches = finished.into_iter().flatten().collect();
    volume
}

#[cfg(test)]
pub(super) mod tests {
    use acvk_renderer::scene::{Material, Mesh, Node, Vertex};

    use super::*;

    /// Rectangles, each as its middle, half its size to the right and up as seen from the front, and its colour.
    pub fn model(walls: &[(Vec3, Vec3, Vec3, f32)]) -> ModelData<'static> {
        let mut data = ModelData {
            nodes: vec![Node {
                name: "ROOT".into(),
                parent: None,
                transform: Mat4::IDENTITY,
            }],
            ..Default::default()
        };
        for &(middle, right, up, color) in walls {
            let corners = [(-1., 1.), (-1., -1.), (1., -1.), (1., 1.)];
            data.meshes.push(Mesh {
                hidden: false,
                node: 0,
                material: data.materials.len(),
                first_index: data.indices.len() as u32,
                index_count: 6,
                first_vertex: data.vertices.len() as u32,
                cast_shadows: true,
                distances: (0., f32::INFINITY),
                lods: Vec::new(),
            });
            data.indices.extend([0, 1, 2, 0, 2, 3]);
            data.vertices.extend(corners.map(|(x, y)| Vertex {
                position: middle + right * x + up * y,
                normal: right.cross(up).normalize(),
                uv: Vec2::ZERO,
                tangent: Vec3::ZERO,
                sway: Default::default(),
            }));
            data.materials.push(Material {
                color,
                ..Default::default()
            });
        }
        data
    }

    /// The value of the closest point: how much of the sky a surface that looks up sees.
    fn open_above(volume: &LightVolume, place: Vec3) -> f32 {
        let at = (place - volume.corner) / LightVolume::BRICK;
        let cell = at.floor().as_uvec3();
        let brick =
            volume.bricks[((cell.z * volume.cells.y + cell.y) * volume.cells.x + cell.x) as usize];
        let point = (at.fract() * STEPS as f32).round().as_uvec3();
        let edge = LightVolume::OPEN_EDGE as u32;
        let point = (point.z * edge + point.y) * edge + point.x;
        let [value, _, up, _] =
            volume.open[brick as usize * LightVolume::OPEN_POINTS + point as usize].map(f32::from);
        value / 255. + (up - 128.) / 254.
    }

    #[test]
    fn a_roof_takes_the_sky_from_what_is_below() {
        let (x, z) = (Vec3::X, Vec3::Z);
        let track = model(&[
            // The ground, and a roof with a lower side.
            (Vec3::ZERO, x * 200., -z * 200., 0.3),
            (Vec3::Y * 5., x * 12., -z * 12., 0.3),
            (Vec3::Y * 4.9, x * 12., z * 12., 0.3),
        ]);
        let mut builder = Builder::default();
        builder.add(&track, &[Mat4::IDENTITY]);
        let line: Vec<_> = (-50..50).map(|i| Vec3::X * i as f32 * 2.).collect();
        let volume = bake(builder, &line).unwrap();
        volume.check().unwrap();

        let below = open_above(&volume, Vec3::new(0., 1., 0.));
        let edge = open_above(&volume, Vec3::new(12., 1., 0.));
        let far = open_above(&volume, Vec3::new(50., 1., 0.));
        assert!(below < 0.2, "{below}");
        assert!((0.3..0.75).contains(&edge), "{edge}");
        assert!(far > 0.93, "{far}");
        // Points below the ground know what is above it.
        assert!(open_above(&volume, Vec3::new(50., -0.6, 0.)) > 0.9);
        assert!(open_above(&volume, Vec3::new(0., -0.6, 0.)) < 0.25);
        // On top of it, nothing is in the way.
        assert!(open_above(&volume, Vec3::new(0., 6., 0.)) > 0.95);
        // The ends of the volume are an open field.
        let end = open_above(&volume, Vec3::new(0., 1., 78.));
        assert!((end - 1.).abs() < 0.01, "{end}");

        // The sun reaches the ground far away, but not that below the roof.
        let ground = |patch: &&Patch| patch.normal.y > 0.9;
        let suns = |patch: &Patch| patch.sun[0].count_ones() + patch.sun[1].count_ones();
        let all: Vec<_> = volume.patches.iter().filter(ground).map(suns).collect();
        assert!(all.iter().any(|suns| *suns >= 63));
        assert!(all.iter().any(|suns| *suns < 16), "{:?}", all.iter().min());
        // What is below the roof looks down and sees no sun at all.
        let roof = volume.patches.iter().filter(|patch| patch.normal.y < -0.9);
        assert!(roof.clone().count() > 10 && roof.clone().all(|patch| suns(patch) == 0));
        assert!(roof.clone().all(|patch| (patch.color.x - 0.3).abs() < 1e-3));
    }

    #[test]
    fn the_part_of_a_large_triangle_in_a_square_has_the_right_height() {
        let slope = [
            Vec3::new(0., 0., 0.),
            Vec3::new(100., 100., 0.),
            Vec3::new(0., 0., 100.),
        ];
        let (low, high) = heights(slope, Vec2::new(10., 5.), 8.).unwrap();
        assert!((low - 10.).abs() < 1e-3 && (high - 18.).abs() < 1e-3);
        assert_eq!(heights(slope, Vec2::new(90., 90.), 8.), None);
    }
}
