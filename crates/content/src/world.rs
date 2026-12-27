//! A car on a track, placed as the game says.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use acvk_renderer::scene::{Camera, Lamp, Lamps, Light, ModelData, Wind};
use acvk_renderer::{Instance, Model, SceneRenderer};
use acvk_state::{Car, State, Transform};
use glam::{Mat4, Vec3};

use crate::Result;
use crate::ai_line::AiLine;
use crate::bake;
use crate::lamps::{self, CarLamps};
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
    /// Masts with lamps, and where they stand. They are only there while the lamps are on.
    masts: Vec<(Model, Vec<Mat4>)>,
    lamps: Vec<Lamp>,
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
    pub fn load(
        renderer: &mut SceneRenderer,
        directory: &Path,
        layout: Option<&str>,
    ) -> Result<(Self, Vec<String>)> {
        let files = Files::track(directory, layout)?;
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
        // Each layout has its own light, as it has its own models.
        let name = match layout {
            Some(layout) => format!("track-{name}-{layout}"),
            None => format!("track-{name}"),
        };
        let line = places_along(directory, layout, 2.0, usize::MAX);
        let (volume, lines) = bake::light_volume(&name, &models, &line);
        log.extend(lines.iter().map(|line| format!("track: {line}")));
        // Without one, that of an earlier track must go.
        renderer.set_light_volume(volume.unwrap_or_default())?;

        let mut trees = Vec::new();
        for (data, roots) in grown {
            trees.push((Model::new(renderer, &data)?, roots));
        }
        let mut lamps = lamps::garage_lamps(&data.pits, &data.model);
        let garages = lamps.len();
        let mut masts = Vec::new();
        if let Some(line) = read_line(directory, layout) {
            let trees: Vec<_> = data.trees.iter().map(|tree| tree.place).collect();
            for rule in &data.masts {
                let places = lamps::place_masts(rule, &line, &data.model, &trees);
                let all = places.iter();
                lamps.extend(all.flat_map(|place| lamps::mast_lamps(rule, place)));
                masts.push((Model::new(renderer, &lamps::mast(rule))?, places));
            }
        }
        log.push(format!(
            "track: {} lamps on masts, {garages} in garages",
            lamps.len() - garages
        ));
        let track = Self {
            transforms: model.transforms(),
            model,
            trees,
            masts,
            lamps,
        };
        Ok((track, log))
    }

    /// The lamps of the track.
    pub fn lamps(&self) -> &[Lamp] {
        &self.lamps
    }

    /// With the masts if the lamps are on.
    pub fn instances(&self, lamps: bool) -> Vec<Instance<'_>> {
        let track = Instance {
            model: &self.model,
            root: Mat4::IDENTITY,
            transforms: &self.transforms,
            fixed: true,
        };
        let masts = self.masts.iter().filter(|_| lamps);
        let trees = self.trees.iter().chain(masts).flat_map(|(model, roots)| {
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

/// How much each kind of a car's lamps shines when it is on, in the order of `Lens`. A white wall in the sun has 1.
const LENSES: [f32; 5] = [2.5, 0.12, 0.7, 4.0, 2e-3];

/// Which lamps are on, for [`Lamps::lenses`].
pub fn lenses(headlights: bool, brakes: bool, track: bool) -> [f32; 5] {
    let on = [headlights, headlights, brakes, track, headlights];
    std::array::from_fn(|i| if on[i] { LENSES[i] } else { 0.0 })
}

pub struct World {
    track: Track,
    car: Model,
    car_transforms: Vec<Mat4>,
    wheels: [Wheel; 4],
    car_lamps: CarLamps,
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
    pub lamps: Lamps,
    /// From 0 to 1.
    pub wetness: f32,
}

/// Places along the line that the game's own drivers take, where a renderer should capture what
/// surfaces reflect. None if the track has no such line.
pub fn reflection_places(track: &Path, layout: Option<&str>) -> Vec<Vec3> {
    /// In metres, for tracks that are not too long for it.
    const SPACING: f32 = 40.0;
    /// About where a car's body is.
    const HEIGHT: f32 = 1.0;
    let mut places = places_along(track, layout, SPACING, SceneRenderer::MAX_PROBES);
    places.iter_mut().for_each(|place| place.y += HEIGHT);
    places
}

/// The line of the game's own drivers. A layout has its own, in a directory with its name.
pub fn line_file(track: &Path, layout: Option<&str>) -> PathBuf {
    let directory = layout.map_or(track.into(), |layout| track.join(layout));
    directory.join("ai/fast_lane.ai")
}

fn read_line(track: &Path, layout: Option<&str>) -> Option<AiLine> {
    let line = std::fs::read(line_file(track, layout));
    AiLine::parse(&line.ok()?).ok()
}

/// Places on the line of the game's own drivers, about as far from each other as asked for, but not more
/// than `most`. None if the track has no such line.
fn places_along(track: &Path, layout: Option<&str>, spacing: f32, most: usize) -> Vec<Vec3> {
    let Some(line) = read_line(track, layout) else {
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
        layout: Option<&str>,
        car: &Path,
        skin: Option<&str>,
    ) -> Result<(Self, Vec<String>)> {
        let (track, mut log) = Track::load(renderer, track_directory, layout)?;
        let files = Files::car(car, skin)?;
        let (mut data, remarks) = files.model()?;
        log.push(describe("car", &data));
        log.extend(shade_car(car, &mut data));
        log.extend(remarks.iter().map(|remark| format!("car: {remark}")));
        let car_lamps = CarLamps::find(&data);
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
        let places = reflection_places(track_directory, layout);
        log.push(format!("track: {} places for reflections", places.len()));
        renderer.set_probes(&places)?;
        let world = Self {
            car_transforms: car.transforms(),
            track,
            car,
            wheels,
            car_lamps,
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
            flags: acvk_state::PRESENT,
            body: body.to_cols_array(),
            wheels,
            ..Car::EMPTY
        }
    }

    /// Without a car if the state has none.
    pub fn view(&mut self, state: &State) -> View<'_> {
        let matrix = |transform: &Transform| Mat4::from_cols_array(transform);
        let focused = state.focused.and_then(|focused| state.cars.get(focused));
        let car = focused
            .filter(|car| car.is_present())
            .unwrap_or(&Car::EMPTY);
        let body = matrix(&car.body);
        let from_world = body.inverse();
        for (i, wheel) in self.wheels.iter().enumerate() {
            // These nodes are children of the root, which does not move them.
            let hub = from_world * matrix(&car.wheels[i]);
            let rolling = hub * Mat4::from_rotation_x(car.rolled[i]);
            for node in &wheel.hub {
                self.car_transforms[*node] = hub;
            }
            for node in &wheel.rolling {
                self.car_transforms[*node] = rolling;
            }
        }
        let on = |light: u32| car.flags & light != 0;
        let (headlights, brakes) = (on(acvk_state::HEADLIGHTS), on(acvk_state::BRAKE_LIGHTS));
        let track_lights = state.lights & acvk_state::TRACK_LIGHTS != 0;
        let mut lamps = self.car_lamps.lamps(&body, headlights, brakes);
        if track_lights {
            lamps.extend_from_slice(self.track.lamps());
        }
        let mut instances = self.track.instances(track_lights);
        if car.is_present() {
            instances.push(Instance {
                model: &self.car,
                root: body,
                transforms: &self.car_transforms,
                fixed: false,
            });
        }
        let camera = &state.camera;
        View {
            camera: Camera {
                eye: camera.eye.into(),
                forward: camera.forward.into(),
                up: camera.up.into(),
                fov: camera.fov,
                near: 0.1,
            },
            light: Light {
                sun_direction: match Vec3::from(state.sun) {
                    Vec3::ZERO => Light::default().sun_direction,
                    sun => sun,
                },
                ..Default::default()
            },
            lamps: Lamps {
                lamps,
                lenses: lenses(headlights, brakes, track_lights),
            },
            wetness: state.wetness,
            instances,
            // A light breeze.
            wind: Wind {
                velocity: Vec3::new(2.4, 0.0, 1.6),
                time: state.time,
            },
        }
    }
}
