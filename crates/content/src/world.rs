//! Cars on a track, placed as the game says.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use acvk_renderer::ash::vk;
use acvk_renderer::scene::{Camera, Lamp, Lamps, Lens, Lenses, Light, ModelData, Sky, Wind};
use acvk_renderer::{Image, Instance, Model, Part, SceneRenderer, Show};
use acvk_state::{BRAKE_LIGHTS, Car, HEADLIGHTS, Look, State};
use glam::{Mat4, Vec3};

use crate::Result;
use crate::ai_line::AiLine;
use crate::bake;
use crate::cars::{CarModel, Garage, USUAL_FOV, look};
use crate::labels::{Fonts, Letter};
use crate::lamps;
use crate::models::{Files, TrackData};
use crate::plants::{Pictures, Random, Species, tree};
use crate::pose::Binding;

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
        let lenses = match lamps {
            true => Lenses::NONE.with(Lens::Floodlight),
            false => Lenses::NONE,
        };
        let track = Instance {
            model: &self.model,
            root: Mat4::IDENTITY,
            transforms: &self.transforms,
            fixed: true,
            lenses,
            show: Default::default(),
        };
        let masts = self.masts.iter().filter(|_| lamps);
        let trees = self.trees.iter().chain(masts).flat_map(|(model, roots)| {
            roots.iter().map(|root| Instance {
                model,
                root: *root,
                transforms: &[Mat4::IDENTITY],
                fixed: true,
                lenses,
                show: Default::default(),
            })
        });
        std::iter::once(track).chain(trees).collect()
    }
}

/// A line for a log.
pub(crate) fn describe(what: &str, data: &ModelData) -> String {
    format!(
        "{what}: {} meshes, {} triangles, {} textures",
        data.meshes.len(),
        data.triangles(),
        data.textures.len()
    )
}

/// How much each kind of lamp's glass shines when it is on, in the order of `Lens`. A white wall in the sun has 1.
pub const LENSES: [f32; 5] = [2.5, 0.12, 0.7, 4.0, 2e-3];

/// What of a car shines.
pub fn lenses(headlights: bool, brakes: bool) -> Lenses {
    let mut lenses = Lenses::NONE;
    if headlights {
        lenses = lenses.with(Lens::Headlight).with(Lens::TailLight);
        lenses = lenses.with(Lens::Dashboard);
    }
    if brakes {
        lenses = lenses.with(Lens::BrakeLight);
    }
    lenses
}

/// A track with the cars that are on it.
pub struct World {
    track: Track,
    /// `None` for those that cannot be loaded.
    cars: HashMap<Look, Option<Arc<CarModel>>>,
    /// The cars of the last state, in the order in which they are drawn.
    placed: Vec<Placed>,
    fonts: Option<Fonts>,
    letters: Vec<Letter>,
}

struct Placed {
    /// In the state's list.
    place: usize,
    look: Look,
    level: usize,
    model: Arc<CarModel>,
    root: Mat4,
    transforms: Vec<Mat4>,
    lenses: Lenses,
    /// If the state has a pose for it.
    binding: Option<Binding>,
    parts: Vec<Part>,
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
    /// Without cars.
    pub fn new(track: Track) -> Self {
        Self {
            track,
            cars: HashMap::new(),
            placed: Vec::new(),
            fonts: None,
            letters: Vec::new(),
        }
    }

    /// Displays only say something with the fonts of the game. `directory` is `content/fonts`.
    pub fn use_fonts(&mut self, directory: PathBuf) {
        self.fonts = Some(Fonts::new(directory));
    }

    /// With a single car. Also returns lines for a log.
    pub fn load(
        renderer: &mut SceneRenderer,
        track: &Path,
        layout: Option<&str>,
        car: &Path,
        skin: Option<&str>,
    ) -> Result<(Self, Vec<String>)> {
        let cars = car.parent().ok_or("not a car directory")?;
        Self::load_all(renderer, track, layout, cars, &[look(car, skin)?])
    }

    /// `cars` is the directory of all cars. Also returns lines for a log.
    pub fn load_all(
        renderer: &mut SceneRenderer,
        track_directory: &Path,
        layout: Option<&str>,
        cars: &Path,
        looks: &[Look],
    ) -> Result<(Self, Vec<String>)> {
        let (track, mut log) = Track::load(renderer, track_directory, layout)?;
        let places = reflection_places(track_directory, layout);
        log.push(format!("track: {} places for reflections", places.len()));
        renderer.set_probes(&places)?;
        let mut garage = Garage::new(renderer, cars);
        let mut world = Self::new(track);
        for look in looks {
            if !world.cars.contains_key(look) {
                world.add(*look, Some(garage.load(look, &mut log)?));
            }
        }
        Ok((world, log))
    }

    /// Cars that look like this are drawn from now on, or never if there is no model.
    pub fn add(&mut self, look: Look, model: Option<Arc<CarModel>>) {
        self.cars.insert(look, model);
    }

    /// Those of cars in the state that `add` was not called for, each once. They are not drawn. That of the focused car
    /// comes first.
    pub fn missing(&self, state: &State) -> Vec<Look> {
        let focused = state.focused.and_then(|focused| state.cars.get(focused));
        let mut missing = Vec::new();
        for car in focused.into_iter().chain(&state.cars) {
            let known = self.cars.contains_key(&car.look) || missing.contains(&car.look);
            if car.is_present() && !known {
                missing.push(car.look);
            }
        }
        missing
    }

    /// Finds out where the cars are, and how detailed they are.
    fn place(&mut self, state: &State) {
        let mut last = std::mem::take(&mut self.placed);
        self.letters.clear();
        let eye = Vec3::from(state.camera.eye);
        // In a narrow picture, far things are as large as closer ones in a wide one.
        let zoom = (state.camera.fov / 2.0).tan().clamp(0.01, 10.0) / (USUAL_FOV / 2.0).tan();
        let distance = |car: &Car| Vec3::from_slice(&car.body[12..15]).distance(eye);
        for (place, car) in state.cars.iter().enumerate() {
            let Some(Some(model)) = self.cars.get(&car.look).filter(|_| car.is_present()) else {
                continue;
            };
            let same = |last: &&mut Placed| last.place == place && last.look == car.look;
            let last = last.iter_mut().find(same);
            let level = last.as_ref().map(|last| last.level);
            let level = model.level(distance(car) * zoom, level);
            let mut binding = last.and_then(|last| last.binding.take());
            let pose = state
                .poses
                .iter()
                .find(|pose| pose.car == place && level == 0);
            let (transforms, parts) = match pose {
                Some(pose) => {
                    if let Some(fonts) = &self.fonts {
                        fonts.letters(pose, &mut self.letters);
                    }
                    model.follow(car, pose, &mut binding)
                }
                None => (model.pose(level, car), Vec::new()),
            };
            let on = |light: u32| car.flags & light != 0;
            self.placed.push(Placed {
                place,
                look: car.look,
                level,
                model: model.clone(),
                root: Mat4::from_cols_array(&car.body),
                transforms,
                lenses: lenses(on(HEADLIGHTS), on(BRAKE_LIGHTS)),
                binding,
                parts,
            });
        }
        // The renderer gives the first one its mirrors and the best reflections.
        let focused = state.focused;
        let first = self
            .placed
            .iter()
            .position(|car| Some(car.place) == focused);
        let first = first.or_else(|| {
            let distance = |car: &Placed| car.root.w_axis.truncate().distance(eye);
            let cars = self.placed.iter().enumerate();
            let closest = cars.min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)));
            closest.map(|(i, _)| i)
        });
        if let Some(first) = first {
            self.placed[..=first].rotate_right(1);
        }
    }

    /// Draws one state, as `SceneRenderer::record` does.
    pub fn record(
        &mut self,
        renderer: &mut SceneRenderer,
        commands: vk::CommandBuffer,
        image: &Image,
        state: &State,
        shared: bool,
    ) -> Result<()> {
        if let Some(fonts) = &mut self.fonts {
            fonts.load(renderer, state);
        }
        let view = self.view(state);
        renderer.set_wind(view.wind);
        renderer.set_wetness(view.wetness);
        renderer.set_lamps(view.lamps);
        let (camera, light) = (&view.camera, &view.light);
        renderer.record(commands, image, camera, light, &view.instances, shared)
    }

    /// Without the cars of `missing`.
    pub fn view(&mut self, state: &State) -> View<'_> {
        self.place(state);
        let track_lights = state.lights & acvk_state::TRACK_LIGHTS != 0;
        let mut lamps = Vec::new();
        for car in &self.placed {
            let on = |light: u32| state.cars[car.place].flags & light != 0;
            let own = &car.model.lamps;
            lamps.extend(own.lamps(&car.root, on(HEADLIGHTS), on(BRAKE_LIGHTS)));
        }
        if track_lights {
            lamps.extend_from_slice(self.track.lamps());
        }
        let mut instances = self.track.instances(track_lights);
        instances.extend(self.placed.iter().map(|car| Instance {
            model: car.model.model(car.level),
            root: car.root,
            transforms: &car.transforms,
            fixed: false,
            lenses: car.lenses,
            show: if car.parts.is_empty() {
                Show::Usual
            } else {
                Show::Each(&car.parts)
            },
        }));
        instances.extend(self.letters.iter().map(|letter| Instance {
            model: letter.model(),
            root: letter.root,
            transforms: &[Mat4::IDENTITY],
            fixed: false,
            lenses: Lenses::NONE,
            show: match letter.shown {
                Some((letter, glow)) => Show::One(letter, glow),
                None => Show::None,
            },
        }));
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
                sky: state.weather.map_or(Sky::SUMMER, |weather| Sky::Real {
                    haze: weather.haze,
                    clouds: weather.clouds,
                }),
                ..Default::default()
            },
            lamps: Lamps {
                lamps,
                lenses: LENSES,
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
