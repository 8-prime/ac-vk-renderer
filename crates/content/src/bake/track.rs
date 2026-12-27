//! Bakes the light volume of a track.

use std::collections::HashMap;
use std::time::Instant;

use acvk_renderer::LightVolume;
use acvk_renderer::scene::ModelData;
use acvk_renderer::volume::{Grid, Patch, RAYS, ray_directions, sun_directions};
use glam::{IVec3, Mat4, Vec2, Vec3, Vec4};

use super::solid::{Builder, Solid};
use super::{Digest, Progress, cache, parallel_with};

/// The volume ends so far from the line that cars drive, in metres: the first of these with which it is not too large
/// for the graphics card.
const REACHES: [f32; 3] = [80.0, 60.0, 45.0];
/// So far from its end it starts to turn into an open field, and so far from it, it is one.
const FADE: [f32; 2] = [25.0, 12.0];
/// Changes when the file of a volume does.
const FORMAT: u32 = 2;
/// Not higher over the lowest ground than this.
const HIGHEST: f32 = 24.0;
/// Room below and above surfaces. Points below a surface are filled from those above.
const BELOW: f32 = 0.6;
const ABOVE: f32 = 1.5;
/// The line of the log if the file cannot be written begins so.
pub const NOT_KEPT: &str = "light volume not kept";
/// Things further away than this do not matter.
const FAR: f32 = 800.0;
/// The size of patches, and that of patches that are far from the point which sees them or that consist of leaves.
const PATCH: [f32; 2] = [2.5, 10.0];
const FAR_PATCH: f32 = 50.0;
/// From this share of rays on that see the wrong side of walls, a point is inside of something.
const INSIDE: f32 = 0.12;

const EDGE: i32 = LightVolume::OPEN_EDGE as i32;
const STEPS: i32 = EDGE - 1;

/// Models at more places than this only count where they are close to the line.
const MANY: usize = 300;

/// Models with all the places where they stand, and places along the track's line. Returns nothing if there is
/// no line, and lines for a log. `name` is that of the file that keeps the result. The volume has at most `most` bricks.
/// `progress` is only called if there is no such file yet.
pub fn light_volume(
    name: &str,
    models: &[(&ModelData, &[Mat4])],
    line: &[Vec3],
    most: usize,
    progress: Progress,
) -> (Option<LightVolume>, Vec<String>) {
    if line.is_empty() {
        return (
            None,
            vec!["no light volume, as the track has no line".into()],
        );
    }
    let start = Instant::now();
    let near = Line::new(line, REACHES[0]);
    let mut builder = Builder::default();
    for (model, roots) in models {
        // A forest has more trees than are worth a look. Those that are far away change little.
        if roots.len() > MANY {
            let close = |root: &&Mat4| near.distance(root.w_axis.truncate()) < near.reach;
            let close: Vec<_> = roots.iter().filter(close).copied().collect();
            builder.add(model, &close);
        } else {
            builder.add(model, roots);
        }
    }
    let mut digest = Digest::new();
    digest.add(FORMAT);
    builder.digest(&mut digest);
    builder.digest_colors(&mut digest);
    line.iter().for_each(|place| digest.add_vector(*place));

    let mut log = Vec::new();
    for reach in REACHES {
        let mut digest = digest;
        digest.add(reach.to_bits());
        let cached = cache::load(name, &digest).and_then(|data| cache::from_bytes(&data));
        if let Some(volume) = cached.filter(|volume| volume.brick_count() <= most) {
            log.push(format!(
                "light volume with {} bricks up to {reach} m away from the cache in {} ms",
                volume.brick_count(),
                start.elapsed().as_millis()
            ));
            return (Some(volume), log);
        }
        let near = Line::new(line, reach);
        let bricks = bricks(&builder, &near);
        if bricks.len() > most {
            log.push(format!(
                "a light volume up to {reach} m away has {} bricks, but {most} is the most for this graphics card",
                bricks.len()
            ));
            continue;
        }
        let volume = bake(builder, &near, &bricks, progress);
        log.push(format!(
            "light volume with {} bricks up to {reach} m away, {} points and {} patches made in {} ms",
            volume.brick_count(),
            volume.rays.len(),
            volume.patches.len(),
            start.elapsed().as_millis()
        ));
        log.push(
            match cache::store(name, &digest, &cache::to_bytes(&volume)) {
                Ok(path) => format!("light volume kept in {}", path.display()),
                Err(error) => format!("{NOT_KEPT}: {error}"),
            },
        );
        return (Some(volume), log);
    }
    log.push("no light volume, everything is lit as on an open field".into());
    (None, log)
}

/// Of a grid as wide as the reach.
fn cell(place: Vec3, reach: f32) -> (i32, i32) {
    let cell = (place / reach).floor().as_ivec3();
    (cell.x, cell.z)
}

/// Tells how far places are from the line, as seen from above.
struct Line<'a> {
    reach: f32,
    cells: HashMap<(i32, i32), Vec<&'a Vec3>>,
}

impl<'a> Line<'a> {
    fn new(line: &'a [Vec3], reach: f32) -> Self {
        let mut cells = HashMap::<_, Vec<_>>::new();
        for place in line {
            cells.entry(cell(*place, reach)).or_default().push(place);
        }
        Self { reach, cells }
    }

    /// Up to `reach`.
    fn distance(&self, place: Vec3) -> f32 {
        let (x, z) = cell(place, self.reach);
        let near = (-1..=1).flat_map(|i| (-1..=1).map(move |j| (x + i, z + j)));
        let near = near.filter_map(|cell| self.cells.get(&cell)).flatten();
        let flat = |p: Vec3| Vec2::new(p.x, p.z);
        near.map(|p| flat(**p).distance(flat(place)))
            .fold(self.reach, f32::min)
    }

    /// How much a place belongs to the open field.
    fn faded(&self, place: Vec3) -> f32 {
        let before = self.reach - self.distance(place);
        let t = ((FADE[0] - before) / (FADE[0] - FADE[1])).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

/// The part of the time that `look_around` takes. The rest is for the suns.
const LOOKING: f32 = 0.93;

/// `bricks` are those of `bricks`.
fn bake(builder: Builder, near: &Line, bricks: &[IVec3], progress: Progress) -> LightVolume {
    let solid = builder.build();
    let lattice = Lattice::new(bricks);
    let seen = look_around(&solid, &lattice, near, &|done| progress(done * LOOKING));
    fill(&lattice, seen, bricks, near, &solid, &|done| {
        progress(LOOKING + done * (1.0 - LOOKING));
    })
}

/// The cells that need bricks, in the order that `Grid` wants.
fn bricks(builder: &Builder, line: &Line) -> Vec<IVec3> {
    let size = LightVolume::BRICK;
    // The lowest and highest surface in each column of cells.
    let mut columns = HashMap::<(i32, i32), (f32, f32)>::new();
    let mut known = HashMap::<(i32, i32), bool>::new();
    let mut is_used = |x: i32, z: i32| {
        *known.entry((x, z)).or_insert_with(|| {
            let middle = (Vec3::new(x as f32, 0.0, z as f32) + 0.5) * size;
            line.distance(middle) < line.reach
        })
    };
    let mut add = |x: i32, z: i32, low: f32, high: f32| {
        let column = columns.entry((x, z)).or_insert((f32::MAX, f32::MIN));
        *column = (column.0.min(low), column.1.max(high));
    };
    builder.outlines(|point| {
        let cell = (point / size).floor().as_ivec3();
        if is_used(cell.x, cell.z) {
            add(cell.x, cell.z, point.y, point.y);
        }
    });
    for triangle in builder.triangles() {
        let corners = triangle.corners();
        let low = corners[0].min(corners[1]).min(corners[2]);
        let high = corners[0].max(corners[1]).max(corners[2]);
        let first = (low / size).floor().as_ivec3();
        let last = (high / size).floor().as_ivec3();
        for z in first.z..=last.z {
            for x in first.x..=last.x {
                if !is_used(x, z) {
                    continue;
                }
                let inside = if first.x == last.x && first.z == last.z {
                    Some((low.y, high.y))
                } else {
                    heights(corners, Vec2::new(x as f32, z as f32) * size.x, size.x)
                };
                if let Some((low, high)) = inside {
                    add(x, z, low, high);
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
    bricks.sort_unstable_by_key(|b| (b.z, b.x, b.y));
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

/// What all points of an open field see, as in `Seen::open`.
const OPEN_FIELD: Vec4 = Vec4::new(0.0, 0.5, 0.0, 0.5);

/// What a point sees.
#[derive(Clone, Copy)]
struct Seen {
    /// As in `LightVolume::open`, but with the value at the end.
    open: Vec4,
    /// Not inside of anything.
    valid: bool,
    /// An index of rays, or `NONE` for points on the open field and those that never have any.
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

fn look_around(
    solid: &Solid,
    lattice: &Lattice,
    near: &Line,
    progress: Progress,
) -> (Vec<Seen>, Rays, Patches) {
    let directions = ray_directions();
    // So that an open field is exactly that.
    let open_sum = directions.iter().filter(|d| d.y > 0.0);
    let open_sum: f32 = open_sum.map(|d| 2.0 * d.y).sum();
    let parts = parallel_with(lattice.points.len(), 1 << 12, progress, |range| {
        let mut seen = Vec::with_capacity(range.len());
        let mut rays = Rays::new();
        let mut patches = Patches::new();
        for i in range {
            let point = lattice.points[i];
            let from = Lattice::place(point);
            if near.faded(from) >= 1.0 {
                seen.push(Seen {
                    open: OPEN_FIELD,
                    valid: true,
                    rays: LightVolume::NONE,
                });
                continue;
            }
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

/// Drops all entries but those with the given numbers. Returns the new number of each, for those that are left.
fn keep_used<T>(entries: &mut Vec<T>, used: impl Iterator<Item = u32>) -> Vec<u32> {
    let mut numbers = vec![LightVolume::NONE; entries.len()];
    used.for_each(|number| numbers[number as usize] = 0);
    let (mut old, mut next) = (0, 0);
    entries.retain(|_| {
        let number: &mut u32 = &mut numbers[old];
        old += 1;
        let keep = *number == 0;
        if keep {
            *number = next;
            next += 1;
        }
        keep
    });
    entries.shrink_to_fit();
    numbers
}

/// Gives points inside of things what those outside see, and puts everything together.
fn fill(
    lattice: &Lattice,
    (mut seen, mut rays, mut patches): (Vec<Seen>, Rays, Patches),
    bricks: &[IVec3],
    line: &Line,
    solid: &Solid,
    progress: Progress,
) -> LightVolume {
    /// Points that are deeper inside of things than so many steps are never used.
    const ROUNDS: usize = 3;
    // For points on the open field, and for patches that are far from all points.
    let mut nowhere = rays.len() as u32;
    rays.push([LightVolume::SKY; RAYS]);
    for seen in &mut seen {
        if seen.rays == LightVolume::NONE {
            seen.rays = nowhere;
        }
    }
    let neighbours = neighbours();
    let mut unknown: Vec<_> = (0..seen.len()).filter(|i| !seen[*i].valid).collect();
    for round in 0..ROUNDS {
        let before = &seen;
        let mut found = Vec::new();
        for i in unknown {
            let point = &lattice.points[i];
            let mut entry = before[i];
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
                entry.open = sum / weight;
            }
            // Those with rays are two steps apart. This looks once more in the first round.
            let mut found_rays = !Lattice::has_rays(*point);
            if !found_rays && let Some((number, _)) = near(2).next() {
                entry.rays = before[number].rays;
                found_rays = true;
            }
            entry.valid = (found_open && found_rays) || round + 1 == ROUNDS;
            found.push((i, entry));
        }
        for (i, entry) in &found {
            seen[*i] = *entry;
        }
        let left = found.into_iter().filter(|(_, entry)| !entry.valid);
        unknown = left.map(|(i, _)| i).collect();
    }

    // Those of points inside of things are not needed any more, and neither is what only these saw.
    let used = seen.iter().map(|seen| seen.rays).chain([nowhere]);
    let numbers = keep_used(&mut rays, used);
    for seen in &mut seen {
        seen.rays = numbers[seen.rays as usize];
    }
    nowhere = numbers[nowhere as usize];
    let hits = rays.as_flattened().iter().copied();
    let numbers = keep_used(
        &mut patches.sums,
        hits.filter(|hit| *hit < LightVolume::LAND),
    );
    for hit in rays.as_flattened_mut() {
        if *hit < LightVolume::LAND {
            *hit = numbers[*hit as usize];
        }
    }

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
        let cells = bricks.iter().map(|brick| (brick - low).as_uvec3());
        volume.grid = Grid::new((high - low + 1).as_uvec3(), cells);
    }
    volume.faded = vec![0.0; rays.len()];
    for brick in bricks {
        for point in in_brick(EDGE) {
            let point = *brick * STEPS + point;
            let seen = &seen[lattice.numbers[&point] as usize];
            let faded = line.faded(Lattice::place(point));
            let open = seen.open.lerp(OPEN_FIELD, faded);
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
            // Points inside of things share those of a neighbour.
            let faded = &mut volume.faded[number as usize];
            *faded = line.faded(Lattice::place(point)).max(*faded);
        }
    }
    volume.faded[nowhere as usize] = 1.0;
    volume.rays = rays;

    // Which suns reach the patches.
    let suns = sun_directions();
    let patches = patches.sums;
    let finished = parallel_with(patches.len(), 1 << 10, progress, |range| {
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
        let brick = volume.grid.brick(cell).unwrap();
        let point = (at.fract() * STEPS as f32).round().as_uvec3();
        let edge = LightVolume::OPEN_EDGE as u32;
        let point = (point.z * edge + point.y) * edge + point.x;
        let [value, _, up, _] =
            volume.open[brick * LightVolume::OPEN_POINTS + point as usize].map(f32::from);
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
        let near = Line::new(&line, REACHES[0]);
        let bricks = bricks(&builder, &near);
        let volume = bake(builder, &near, &bricks, &|_| ());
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
    fn a_narrower_volume_ends_as_an_open_field_too() {
        let (x, z) = (Vec3::X, Vec3::Z);
        let track = model(&[
            (Vec3::ZERO, x * 200., -z * 200., 0.3),
            (Vec3::Y * 5., x * 12., -z * 100., 0.3),
            (Vec3::Y * 4.9, x * 12., z * 100., 0.3),
        ]);
        let line: Vec<_> = (-50..50).map(|i| Vec3::X * i as f32 * 2.).collect();
        let mut wider = usize::MAX;
        for reach in REACHES {
            let mut builder = Builder::default();
            builder.add(&track, &[Mat4::IDENTITY]);
            let near = Line::new(&line, reach);
            let bricks = bricks(&builder, &near);
            assert!(bricks.len() < wider, "{reach}");
            wider = bricks.len();
            let volume = bake(builder, &near, &bricks, &|_| ());
            volume.check().unwrap();
            // The roof goes on to the end of the volume, but it takes less and less of the sky.
            let open = |z: f32| open_above(&volume, Vec3::new(0., 1., z));
            assert!(open(0.) < 0.1 && open(reach - 28.) < 0.1, "{reach}");
            assert!((open(reach - 8.) - 1.).abs() < 0.01, "{reach}");
        }
    }

    #[test]
    fn unused_entries_go_and_the_others_get_new_numbers() {
        let mut entries = vec!['a', 'b', 'c', 'd'];
        let numbers = keep_used(&mut entries, [3, 1, 3].into_iter());
        assert_eq!(entries, ['b', 'd']);
        let none = LightVolume::NONE;
        assert_eq!(numbers, [none, 0, none, 1]);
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
