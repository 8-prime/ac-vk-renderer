//! A car on a track, placed as the game says.

use std::collections::BTreeMap;
use std::path::Path;

use acvk_renderer::scene::{Camera, Light, ModelData, Wind};
use acvk_renderer::{Instance, Model, SceneRenderer};
use acvk_state::{Car, State, Transform};
use glam::{Mat4, Vec3};

use crate::Result;
use crate::ai_line::AiLine;
use crate::bake;
use crate::models::{Files, TrackData};
use crate::plants::{Pictures, Random, Species, tree};

/// In the order of `acvk_state::Car::wheels`.
const WHEELS: [&str; 4] = ["LF", "RF", "LR", "RR"];

/// A track in GPU memory, with its trees.
pub struct Track {
    model: Model,
    transforms: Vec<Mat4>,
    /// Models of trees, and where each of them stands.
    trees: Vec<(Model, Vec<Mat4>)>,
}

/// How many different trees of a species there are.
fn variants(species: Species) -> u32 {
    match species {
        Species::Round | Species::Layered => 4,
        _ => 2,
    }
}

/// Models of the trees of a track that are more than a part of its own model, and where each of them stands.
pub fn grow_trees(data: &TrackData, pictures: &Pictures) -> Vec<(ModelData<'static>, Vec<Mat4>)> {
    // Which tree stands where depends on the place alone.
    let mut places = BTreeMap::<_, Vec<_>>::new();
    for tree in &data.trees {
        let mut random =
            Random::new(tree.place.x.to_bits() ^ tree.place.z.to_bits().rotate_left(9));
        let variant = (random.next() * variants(tree.species) as f32) as u32;
        let turned = random.between(0.0, std::f32::consts::TAU);
        let list = places.entry((tree.species, variant)).or_default();
        list.push((tree.place, tree.height, turned));
    }
    let grown: Vec<_> = std::thread::scope(|scope| {
        let threads = places
            .keys()
            .map(|(species, variant)| scope.spawn(move || tree(*species, *variant, pictures)));
        let threads: Vec<_> = threads.collect();
        let grown = threads.into_iter().map(|thread| thread.join());
        grown.map(|tree| tree.expect("no panic")).collect()
    });
    let roots = grown
        .iter()
        .zip(places.values())
        .map(|((_, height), places)| {
            let roots = places.iter().map(|(place, wanted, turned)| {
                Mat4::from_translation(*place)
                    * Mat4::from_rotation_y(*turned)
                    * Mat4::from_scale(Vec3::splat(wanted / height))
            });
            roots.collect::<Vec<_>>()
        });
    let roots: Vec<_> = roots.collect();
    let grown = grown.into_iter().map(|(tree, _)| tree);
    grown.zip(roots).collect()
}

impl Track {
    /// Also returns lines for a log.
    pub fn load(renderer: &mut SceneRenderer, directory: &Path) -> Result<(Self, Vec<String>)> {
        let files = Files::track(directory)?;
        let pictures = Pictures::load();
        let data = files.track_with_plants(&pictures)?;
        let mut log = vec![describe("track", &data.model)];
        log.extend(data.remarks.iter().map(|remark| format!("track: {remark}")));
        log.push(match pictures.directory() {
            Some(directory) => format!("track: textures from {}", directory.display()),
            None => "track: no textures for trees, run scripts/setup-assets.sh".into(),
        });
        let model = Model::new(renderer, &data.model)?;

        let grown = grow_trees(&data, &pictures);
        let mut models = vec![(&data.model, &[Mat4::IDENTITY][..])];
        models.extend(grown.iter().map(|(tree, roots)| (tree, &**roots)));
        let name = directory.file_name().unwrap_or_default().to_string_lossy();
        let line = places_along(directory, 2.0, usize::MAX);
        let (volume, lines) = bake::light_volume(&format!("track-{name}"), &models, &line);
        log.extend(lines.iter().map(|line| format!("track: {line}")));
        // Without one, that of an earlier track must go.
        renderer.set_light_volume(volume.unwrap_or_default())?;

        let mut trees = Vec::new();
        for (data, roots) in grown {
            trees.push((Model::new(renderer, &data)?, roots));
        }
        let track = Self {
            transforms: model.transforms(),
            model,
            trees,
        };
        Ok((track, log))
    }

    pub fn instances(&self) -> Vec<Instance<'_>> {
        let track = Instance {
            model: &self.model,
            root: Mat4::IDENTITY,
            transforms: &self.transforms,
            fixed: true,
        };
        let trees = self.trees.iter().flat_map(|(model, roots)| {
            roots.iter().map(|root| Instance {
                model,
                root: *root,
                transforms: &[Mat4::IDENTITY],
                fixed: true,
            })
        });
        std::iter::once(track).chain(trees).collect()
    }
}

/// A line for a log.
fn describe(what: &str, data: &ModelData) -> String {
    format!(
        "{what}: {} meshes, {} triangles, {} textures",
        data.meshes.len(),
        data.triangles(),
        data.textures.len()
    )
}

pub struct World {
    track: Track,
    car: Model,
    car_transforms: Vec<Mat4>,
    wheels: [Wheel; 4],
}

/// Nodes of the car's model.
struct Wheel {
    /// Tyre, rim and brake disc.
    rolling: Vec<usize>,
    /// The brake caliper and other parts that only follow the steering.
    hub: Vec<usize>,
}

/// What to draw for one state.
pub struct View<'a> {
    pub camera: Camera,
    pub light: Light,
    pub instances: Vec<Instance<'a>>,
    pub wind: Wind,
}

/// Places along the line that the game's own drivers take, where a renderer should capture what
/// surfaces reflect. None if the track has no such line.
pub fn reflection_places(track: &Path) -> Vec<Vec3> {
    /// In metres, for tracks that are not too long for it.
    const SPACING: f32 = 40.0;
    /// About where a car's body is.
    const HEIGHT: f32 = 1.0;
    let mut places = places_along(track, SPACING, SceneRenderer::MAX_PROBES);
    places.iter_mut().for_each(|place| place.y += HEIGHT);
    places
}

/// Places on the line of the game's own drivers, about as far from each other as asked for, but not more
/// than `most`. None if the track has no such line.
fn places_along(track: &Path, spacing: f32, most: usize) -> Vec<Vec3> {
    let line = std::fs::read(track.join("ai/fast_lane.ai"));
    let Some(line) = line.ok().and_then(|data| AiLine::parse(&data).ok()) else {
        return Vec::new();
    };
    let count = (line.length() / spacing) as usize;
    let count = count.clamp(1, most);
    let step = line.length() / count as f32;
    (0..count).map(|i| line.at(i as f32 * step)).collect()
}

/// Darkens the parts of a car that the rest of it covers. Returns lines for a log.
pub fn shade_car(directory: &Path, model: &mut ModelData) -> Vec<String> {
    let name = directory.file_name().unwrap_or_default().to_string_lossy();
    bake::shade_car(&format!("car-{name}"), model)
}

impl World {
    /// Also returns lines for a log.
    pub fn load(
        renderer: &mut SceneRenderer,
        track_directory: &Path,
        car: &Path,
        skin: Option<&str>,
    ) -> Result<(Self, Vec<String>)> {
        let (track, mut log) = Track::load(renderer, track_directory)?;
        let files = Files::car(car, skin)?;
        let (mut data, remarks) = files.model()?;
        log.push(describe("car", &data));
        log.extend(shade_car(car, &mut data));
        log.extend(remarks.iter().map(|remark| format!("car: {remark}")));
        let car = Model::new(renderer, &data)?;
        let wheels = WHEELS.map(|wheel| {
            let nodes = |kinds: &[&str]| {
                let names = kinds.iter().map(|kind| format!("{kind}_{wheel}"));
                names.filter_map(|name| car.node(&name)).collect()
            };
            Wheel {
                rolling: nodes(&["WHEEL", "DISC"]),
                hub: nodes(&["SUSP"]),
            }
        });
        let places = reflection_places(track_directory);
        log.push(format!("track: {} places for reflections", places.len()));
        renderer.set_probes(&places)?;
        let world = Self {
            car_transforms: car.transforms(),
            track,
            car,
            wheels,
        };
        Ok((world, log))
    }

    /// The car at a place, with its wheels as in its file.
    pub fn parked_car(&self, body: Mat4) -> Car {
        let file = self.car.transforms();
        let wheels = self.wheels.each_ref().map(|wheel| {
            let node = wheel.rolling.first();
            let hub = node.map_or(Mat4::IDENTITY, |node| file[*node]);
            (body * hub).to_cols_array()
        });
        Car {
            body: body.to_cols_array(),
            wheels,
            rolled: [0.0; 4],
        }
    }

    pub fn view(&mut self, state: &State) -> View<'_> {
        let matrix = |transform: &Transform| Mat4::from_cols_array(transform);
        let body = matrix(&state.car.body);
        let from_world = body.inverse();
        for (i, wheel) in self.wheels.iter().enumerate() {
            // These nodes are children of the root, which does not move them.
            let hub = from_world * matrix(&state.car.wheels[i]);
            let rolling = hub * Mat4::from_rotation_x(state.car.rolled[i]);
            for node in &wheel.hub {
                self.car_transforms[*node] = hub;
            }
            for node in &wheel.rolling {
                self.car_transforms[*node] = rolling;
            }
        }
        let mut instances = self.track.instances();
        instances.push(Instance {
            model: &self.car,
            root: body,
            transforms: &self.car_transforms,
            fixed: false,
        });
        let camera = &state.camera;
        View {
            camera: Camera {
                eye: camera.eye.into(),
                forward: camera.forward.into(),
                up: camera.up.into(),
                fov: camera.fov,
                near: 0.1,
            },
            light: Light::default(),
            instances,
            // A light breeze.
            wind: Wind {
                velocity: Vec3::new(2.4, 0.0, 1.6),
                time: state.time,
            },
        }
    }
}
