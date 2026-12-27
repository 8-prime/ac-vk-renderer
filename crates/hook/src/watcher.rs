//! Finds the camera and the cars in the game's own draws.
//!
//! AC's shaders take a camera, a transform and a light from constant buffers with a fixed layout, which
//! the files in `system/shaders/win` describe. Each draw of a car's mesh thus says where the car is:
//! undo the place that the mesh has in the car's model. Most of a car's meshes agree on it, and those that do not
//! hang on something that moves.

use std::fmt;
use std::sync::Arc;

use acvk_content::parts::{Joint, MeshSize, Parts, Place};
use acvk_renderer::scene::Lens;
use acvk_state::{BRAKE_LIGHTS, Camera, Car, HEADLIGHTS, Look, PRESENT, State};
use glam::{Mat4, Vec3};

use crate::quick::QuickMap;

/// In 4-byte numbers. Enough for a camera, a transform or a light, and not for a skeleton.
pub const BLOCK: usize = 64;

/// The content of a constant buffer, with zeros behind its end.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C, align(16))]
pub struct Block(pub [f32; BLOCK]);

impl Block {
    pub const ZERO: Self = Self([0.0; BLOCK]);
}

impl fmt::Display for Block {
    /// The numbers without the zeros at the end.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let end = self.0.iter().rposition(|number| *number != 0.0);
        for number in &self.0[..end.map_or(0, |end| end + 1)] {
            write!(f, "{number} ")?;
        }
        Ok(())
    }
}

/// What the game gives its shaders with a draw. The names are those of its own shaders.
#[derive(Clone, Copy, Debug, Default)]
pub struct Constants {
    /// `cbCamera`, slot 0 of the vertex shader.
    pub camera: Option<Block>,
    /// `cbPerObject`, slot 1 of the vertex shader.
    pub object: Option<Block>,
    /// `cbLighting`, slot 2 of the vertex shader.
    pub lighting: Option<Block>,
    /// `cbMaterial`, slot 4 of the pixel shader. Other shaders have more in it, but it starts the same.
    pub material: Option<Block>,
}

#[derive(Clone, Copy, Debug)]
pub struct Draw {
    /// Into a target of the size of the screen, with a depth buffer.
    pub on_screen: bool,
    pub mesh: MeshSize,
    /// The address of the vertex buffer. Each car has its own, also if there are two of a kind.
    pub buffer: usize,
    pub constants: Constants,
}

/// What other places know.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hints {
    /// The position of the player's car, not of this very frame.
    pub player: Option<Vec3>,
    pub player_brakes: bool,
}

/// The vertex buffers in the order in which the game made them. It loads its cars one after the
/// other, so the first buffer for the body of an Abarth belongs to the first Abarth.
#[derive(Default)]
pub struct Buffers {
    /// By address: the size, and how many of this size there were before.
    places: QuickMap<usize, (u32, usize)>,
    counts: QuickMap<u32, usize>,
}

impl Buffers {
    pub fn made(&mut self, address: usize, bytes: u32) {
        let count = self.counts.entry(bytes).or_default();
        self.places.insert(address, (bytes, *count));
        *count += 1;
    }

    /// How many buffers of the same size were there before this one, and how many there are in all.
    pub fn place(&self, address: usize) -> Option<(usize, usize)> {
        let (bytes, place) = self.places.get(&address)?;
        Some((*place, self.counts[bytes]))
    }

    /// Which of `count` cars a buffer belongs to. `None` if other things have buffers of this size.
    fn owner(&self, address: usize, count: usize) -> Option<usize> {
        let (place, all) = self.place(address)?;
        (all == count).then_some(place)
    }
}

/// Cars that look the same but for their skins, perhaps under different names.
struct Kind {
    parts: Arc<Parts>,
    /// Places in the session.
    cars: Vec<usize>,
    /// Meshes with one place, that no other kind has: from the mesh to the car, and back.
    body: QuickMap<MeshSize, (Mat4, Mat4)>,
    draws: QuickMap<MeshSize, Vec<Seen>>,
}

struct Seen {
    transform: Mat4,
    buffer: usize,
    /// How much the mesh shines, on the screen. Other passes have no material.
    emission: Option<f32>,
    claimed: bool,
}

/// Draws that agree on where a car is.
struct Cluster {
    root: Mat4,
    /// How far the best mesh is from the car's origin. Nearby ones are more exact.
    offset: f32,
    votes: Vec<(MeshSize, usize)>,
}

struct Found {
    root: Mat4,
    owner: Option<usize>,
}

struct Slot {
    look: Look,
    /// As it was last seen.
    car: Car,
    /// The wheels in the space of the car: hub and rolling.
    wheels: [Option<(Mat4, f32)>; 4],
}

pub struct Watcher {
    slots: Vec<Slot>,
    kinds: Vec<Kind>,
    /// The kinds that have a mesh.
    owners: QuickMap<MeshSize, Vec<usize>>,
    /// With the light, and the number of draws.
    cameras: Vec<(Block, Option<Block>, u32)>,
    /// The one of the last draw on the screen.
    camera: Option<usize>,
}

/// Two meshes of one car agree about its place up to this, in metres and in the axes.
const AGREEMENT: f32 = 2e-3;
/// No part of a car is as far as this from where its model has it.
const REACH: f32 = 3.0;
/// The suspension moves less than this.
const TRAVEL: f32 = 0.5;

impl Watcher {
    /// For the cars of a session, in the order in which the game loads them. A car without parts cannot be seen.
    pub fn new(cars: Vec<(Look, Option<Arc<Parts>>)>) -> Self {
        let mut kinds: Vec<Kind> = Vec::new();
        for (i, (_, parts)) in cars.iter().enumerate() {
            let Some(parts) = parts else { continue };
            match kinds.iter_mut().find(|kind| kind.parts.is_like(parts)) {
                Some(kind) => kind.cars.push(i),
                None => kinds.push(Kind {
                    parts: parts.clone(),
                    cars: vec![i],
                    body: QuickMap::default(),
                    draws: QuickMap::default(),
                }),
            }
        }
        let mut owners = QuickMap::<MeshSize, Vec<usize>>::default();
        for (i, kind) in kinds.iter().enumerate() {
            for size in kind.parts.meshes.keys() {
                owners.entry(*size).or_default().push(i);
            }
        }
        for kind in &mut kinds {
            let unique = kind.parts.meshes.iter().filter_map(|(size, places)| {
                let [place] = &places[..] else { return None };
                (owners[size].len() == 1 && place.joint.is_none())
                    .then(|| (*size, (place.to_car, place.to_car.inverse())))
            });
            kind.body = unique.collect();
        }
        let slot = |(look, _)| Slot {
            look,
            car: Car { look, ..Car::EMPTY },
            wheels: [None; 4],
        };
        Self {
            slots: cars.into_iter().map(slot).collect(),
            kinds,
            owners,
            cameras: Vec::new(),
            camera: None,
        }
    }

    /// Whether a mesh may be a part of a car.
    pub fn knows(&self, mesh: &MeshSize) -> bool {
        self.owners.contains_key(mesh)
    }

    /// Stands for `draw` if the draw is on the screen, no car has its mesh, and the last draw on the screen had the
    /// same camera.
    pub fn draw_other(&mut self) {
        if let Some(camera) = self.camera {
            self.cameras[camera].2 += 1;
        }
    }

    pub fn draw(&mut self, draw: &Draw) {
        let constants = &draw.constants;
        if draw.on_screen {
            let camera = constants.camera.filter(is_perspective);
            self.camera = camera.map(|camera| {
                let mut known = self.cameras.iter();
                known
                    .position(|(block, ..)| *block == camera)
                    .unwrap_or_else(|| {
                        self.cameras.push((camera, constants.lighting, 0));
                        self.cameras.len() - 1
                    })
            });
            self.draw_other();
        }
        let Some(object) = constants.object else {
            return;
        };
        let Some(owners) = self.owners.get(&draw.mesh) else {
            return;
        };
        let transform = matrix(&object.0[..16]);
        // Things that stand still have no transform, and hidden ones have zeros.
        if !is_rigid(&transform) || transform == Mat4::IDENTITY {
            return;
        }
        for owner in owners {
            let material = constants.material.filter(|_| draw.on_screen);
            let emission = material.map(|m| m.0[4].max(m.0[5]).max(m.0[6]));
            let draws = &mut self.kinds[*owner].draws;
            draws.entry(draw.mesh).or_default().push(Seen {
                transform,
                buffer: draw.buffer,
                emission,
                claimed: false,
            });
        }
    }

    /// The state in the frame whose draws came since the last call. `None` if it had no scene.
    pub fn finish(&mut self, frame: u32, buffers: &Buffers, hints: &Hints) -> Option<State> {
        self.camera = None;
        let cameras = std::mem::take(&mut self.cameras);
        let (camera, lighting, _) = cameras.into_iter().max_by_key(|(.., count)| *count)?;
        for slot in &mut self.slots {
            slot.car.flags = 0;
        }
        for kind in &mut self.kinds {
            let draws = &mut kind.draws;
            let mut found = find(&kind.body, draws, kind.cars.len(), buffers);
            assign(&mut found, &kind.cars, &self.slots, hints);
            for car in &found {
                let Some(owner) = car.owner else { continue };
                let slot = &mut self.slots[kind.cars[owner]];
                slot.see(&car.root, &kind.parts, draws);
            }
            draws.values_mut().for_each(Vec::clear);
        }
        let eye = Vec3::from_slice(&camera.0[48..51]);
        if let Some(player) = self.slots.first_mut()
            && player.car.is_present()
            && hints.player_brakes
        {
            player.car.flags |= BRAKE_LIGHTS;
        }
        Some(State {
            frame,
            // In milliseconds. It stops when the game is paused.
            time: lighting.map_or(0.0, |light| light.0[37] / 1000.0),
            camera: Camera {
                eye: eye.into(),
                // The rows of the view matrix are the camera's axes: right, up and back.
                forward: [-camera.0[8], -camera.0[9], -camera.0[10]],
                up: [camera.0[4], camera.0[5], camera.0[6]],
                fov: 2.0 * (1.0 / camera.0[21]).atan(),
            },
            focused: self.focused(eye),
            // The game has the direction in which the light goes.
            sun: lighting.map_or([0.0; 3], |light| [-light.0[0], -light.0[1], -light.0[2]]),
            // AC has no rain, and no lamps on its tracks.
            wetness: 0.0,
            lights: 0,
            cars: self.slots.iter().map(|slot| slot.car).collect(),
            poses: Vec::new(),
            weather: None,
        })
    }

    /// The player's car if the camera is near it. Else whoever reads this may choose.
    fn focused(&self, eye: Vec3) -> Option<usize> {
        const NEAR: f32 = 12.0;
        let player = &self.slots.first()?.car;
        let at = Vec3::from_slice(&player.body[12..15]);
        (player.is_present() && at.distance(eye) < NEAR).then_some(0)
    }
}

/// The game's matrices are for column vectors, and stored by rows.
fn matrix(values: &[f32]) -> Mat4 {
    Mat4::from_cols_slice(values).transpose()
}

/// `ksProjection` starts at the 16th number.
fn is_perspective(camera: &Block) -> bool {
    let numbers = camera.0[..56].iter().all(|number| number.is_finite());
    numbers && camera.0[30] == -1.0 && camera.0[21] > 0.0
}

pub fn is_rigid(transform: &Mat4) -> bool {
    let axes = [transform.x_axis, transform.y_axis, transform.z_axis];
    let whole = axes.map(|axis| (axis.truncate().length_squared() - 1.0).abs() < 0.05);
    transform.is_finite() && whole == [true; 3]
}

fn agree(a: &Mat4, b: &Mat4) -> bool {
    a.abs_diff_eq(*b, AGREEMENT)
}

/// Finds up to `most` cars of a kind.
fn find(
    body: &QuickMap<MeshSize, (Mat4, Mat4)>,
    draws: &mut QuickMap<MeshSize, Vec<Seen>>,
    most: usize,
    buffers: &Buffers,
) -> Vec<Found> {
    let mut clusters: Vec<Cluster> = Vec::new();
    // Clusters by their place, as there may be many draws.
    let mut cells = QuickMap::<[i32; 3], Vec<usize>>::default();
    for (size, (to_car, from_car)) in body {
        let offset = to_car.w_axis.truncate().length();
        for (i, seen) in draws.get(size).into_iter().flatten().enumerate() {
            let root = seen.transform * *from_car;
            let cell = root.w_axis.truncate().floor().as_ivec3().to_array();
            let near = cells.entry(cell).or_default();
            let same = near.iter().find(|c| agree(&clusters[**c].root, &root));
            match same {
                Some(cluster) => {
                    let cluster = &mut clusters[*cluster];
                    cluster.votes.push((*size, i));
                    if offset < cluster.offset {
                        (cluster.root, cluster.offset) = (root, offset);
                    }
                }
                None => {
                    near.push(clusters.len());
                    clusters.push(Cluster {
                        root,
                        offset,
                        votes: vec![(*size, i)],
                    });
                }
            }
        }
    }
    clusters.sort_by_key(|cluster| std::cmp::Reverse(cluster.votes.len()));

    let mut found = Vec::new();
    for cluster in clusters {
        if found.len() == most {
            break;
        }
        let free = cluster.votes.iter();
        let free: Vec<_> = free.filter(|(size, i)| !draws[size][*i].claimed).collect();
        if free.len() * 2 <= cluster.votes.len() {
            continue;
        }
        let mut owners = vec![0; most];
        for (size, i) in &free {
            if let Some(owner) = buffers.owner(draws[size][*i].buffer, most) {
                owners[owner] += 1;
            }
        }
        let owner = (0..most).max_by_key(|i| owners[*i]);
        let owner = owner.filter(|i| owners[*i] > 0);
        let mut sizes: Vec<_> = free.iter().map(|(size, _)| *size).collect();
        sizes.sort();
        sizes.dedup();
        // The simplest model of a distant car can be a single mesh. A thing on the track with the same size
        // would add to the number of its buffers.
        if sizes.len() < 3 && owner.is_none() {
            continue;
        }
        claim(body, draws, &cluster.root);
        found.push(Found {
            root: cluster.root,
            owner,
        });
    }
    found
}

/// Takes the draws of a car out of the search, also of its doors and wings that point elsewhere.
fn claim(
    body: &QuickMap<MeshSize, (Mat4, Mat4)>,
    draws: &mut QuickMap<MeshSize, Vec<Seen>>,
    root: &Mat4,
) {
    for (size, (to_car, _)) in body {
        let Some(draws) = draws.get_mut(size) else {
            continue;
        };
        let expected = (*root * *to_car).w_axis.truncate();
        let distance = |seen: &Seen| seen.transform.w_axis.truncate().distance(expected);
        let free = draws.iter().filter(|seen| !seen.claimed);
        let best = free.min_by(|a, b| distance(a).total_cmp(&distance(b)));
        let Some(buffer) = best.filter(|b| distance(b) < REACH).map(|b| b.buffer) else {
            continue;
        };
        for seen in draws.iter_mut().filter(|seen| seen.buffer == buffer) {
            seen.claimed = true;
        }
    }
}

/// Decides which of the cars of a kind each one is, where its buffers do not say so.
fn assign(found: &mut [Found], cars: &[usize], slots: &[Slot], hints: &Hints) {
    let mut free = vec![true; cars.len()];
    for car in found.iter_mut() {
        car.owner = car
            .owner
            .filter(|owner| std::mem::replace(&mut free[*owner], false));
    }
    // The closest pairs of a place and a car that was there. Cars that were not seen yet come last.
    let distance = |car: &Found, i: usize| {
        let last = &slots[cars[i]].car.body;
        let last = (*last != acvk_state::IDENTITY).then(|| Vec3::from_slice(&last[12..15]));
        let known = hints.player.filter(|_| cars[i] == 0).or(last);
        known.map_or(f32::MAX, |known| known.distance(car.root.w_axis.truncate()))
    };
    let mut pairs = Vec::new();
    for (place, car) in found.iter().enumerate() {
        if car.owner.is_none() {
            let choices = (0..cars.len()).filter(|i| free[*i]);
            pairs.extend(choices.map(|i| (distance(car, i), place, i)));
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, place, i) in pairs {
        if free[i] && found[place].owner.is_none() {
            found[place].owner = Some(i);
            free[i] = false;
        }
    }
}

impl Slot {
    /// Takes over what is drawn of a car that stands at `root`.
    fn see(&mut self, root: &Mat4, parts: &Parts, draws: &QuickMap<MeshSize, Vec<Seen>>) {
        let to_car = root.inverse();
        let mut wheels = [None; 4];
        let mut hubs = [None; 4];
        let mut shines = [0.0_f32; 2];
        for (size, places) in &parts.meshes {
            let Some(draws) = draws.get(size).filter(|draws| !draws.is_empty()) else {
                continue;
            };
            for place in places {
                if let Some((joint, to_joint)) = place.joint {
                    let (Joint::Wheel(i) | Joint::Hub(i)) = joint;
                    let target = match joint {
                        Joint::Wheel(_) => &mut wheels[i],
                        Joint::Hub(_) => &mut hubs[i],
                    };
                    if target.is_none() {
                        *target = joint_of(&to_car, parts.wheels[i], to_joint, draws);
                    }
                }
                let lamp = match place.lens {
                    Some(Lens::Headlight) => &mut shines[0],
                    Some(Lens::BrakeLight) => &mut shines[1],
                    _ => continue,
                };
                *lamp = lamp.max(emission(&to_car, place, draws));
            }
        }
        for (i, known) in self.wheels.iter_mut().enumerate() {
            // A wheel that nobody sees keeps its place in the car.
            match (wheels[i], hubs[i]) {
                (Some(wheel), hub) => *known = Some(roll(&wheel, hub)),
                (None, Some(hub)) => *known = Some((hub, known.map_or(0.0, |(_, rolled)| rolled))),
                (None, None) => {}
            }
        }
        let on = |lamp: bool, flag| if lamp { flag } else { 0 };
        self.car = Car {
            flags: PRESENT
                | on(shines[0] > HEADLIGHT_ON, HEADLIGHTS)
                | on(shines[1] > BRAKE_LIGHT_ON, BRAKE_LIGHTS),
            body: root.to_cols_array(),
            wheels: self
                .wheels
                .map(|wheel| wheel.map_or([0.0; 16], |(hub, _)| (*root * hub).to_cols_array())),
            rolled: self
                .wheels
                .map(|wheel| wheel.map_or(0.0, |(_, rolled)| rolled)),
            look: self.look,
        };
    }
}

/// The game's lamps have about 100 to 300 when they are on. Lamps for the day have a few.
const HEADLIGHT_ON: f32 = 20.0;
/// Some cars use the brake light as a tail light too, with less.
const BRAKE_LIGHT_ON: f32 = 60.0;

/// Where a joint is in the car, from the draws of a mesh on it. `file` is where the model has it, which tells the
/// four wheels and the wheels of other cars apart.
fn joint_of(to_car: &Mat4, file: Option<Vec3>, to_joint: Mat4, draws: &[Seen]) -> Option<Mat4> {
    let from_joint = to_joint.inverse();
    let joints = draws
        .iter()
        .map(|seen| *to_car * seen.transform * from_joint);
    let distance = |joint: &Mat4| file.map_or(0.0, |at| joint.w_axis.truncate().distance(at));
    let near = joints.filter(|joint| distance(joint) < TRAVEL);
    near.min_by(|a, b| distance(a).total_cmp(&distance(b)))
}

fn emission(to_car: &Mat4, place: &Place, draws: &[Seen]) -> f32 {
    /// Lamps are on lids and doors too.
    const NEAR: f32 = 0.5;
    let expected = place.to_car.w_axis.truncate();
    let own = draws.iter().filter(|seen| {
        let at = to_car.transform_point3(seen.transform.w_axis.truncate());
        at.distance(expected) < NEAR
    });
    own.filter_map(|seen| seen.emission).fold(0.0, f32::max)
}

/// Splits the transform of a wheel into that of its hub and the angle by which it has rolled.
pub fn roll(wheel: &Mat4, hub: Option<Mat4>) -> (Mat4, f32) {
    let hub = hub.unwrap_or_else(|| {
        // The axle is right. Without the rolling, the wheel stands upright in the car.
        let axle = wheel.x_axis.truncate().normalize_or(Vec3::X);
        let ahead = axle.cross(Vec3::Y).normalize_or(Vec3::Z);
        let up = ahead.cross(axle);
        Mat4::from_cols(
            axle.extend(0.0),
            up.extend(0.0),
            ahead.extend(0.0),
            wheel.w_axis,
        )
    });
    let up = wheel.y_axis.truncate();
    let rolled = up
        .dot(hub.z_axis.truncate())
        .atan2(up.dot(hub.y_axis.truncate()));
    (hub, rolled)
}

#[cfg(test)]
mod tests;
