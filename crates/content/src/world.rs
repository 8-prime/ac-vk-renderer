//! Cars on a track, placed as the game says.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use acvk_renderer::ash::vk;
use acvk_renderer::scene::{Camera, Lamp, Lamps, Lens, Lenses, Light, ModelData, Sky, Wind};
use acvk_renderer::volume::{RAYS, sun_weights};
use acvk_renderer::{Image, Instance, LightVolume, Model, Part, SceneRenderer, Show};
use acvk_state::{BRAKE_LIGHTS, Car, HEADLIGHTS, Look, State};
use glam::{Mat4, Vec3};

use crate::Result;
use crate::ai_line::AiLine;
use crate::bake;
use crate::cars::{CarModel, Garage, USUAL_FOV, look};
use crate::labels::{Fonts, Letter};
use crate::lamps;
use crate::models::{Files, TrackData};
use crate::plants::cards::PlacedTree;
use crate::plants::impostor::{Impostors, Place};
use crate::plants::{Pictures, Random, Species, tree};
use crate::pose::Binding;

/// A track in GPU memory, with its trees.
pub struct Track {
    model: Model,
    transforms: Vec<Mat4>,
    /// Models of trees, and where each of them stands.
    trees: Vec<(Model, Vec<Mat4>)>,
    forest: Forest,
    /// Masts with lamps, and where they stand. They are only there while the lamps are on.
    masts: Vec<(Model, Vec<Mat4>)>,
    lamps: Vec<Lamp>,
    shade: Shade,
}

/// How much light there is along the line, as eyes get used to the dark below trees.
#[derive(Default)]
struct Shade {
    places: Vec<Shaded>,
}

struct Shaded {
    place: Vec3,
    /// The part of the sky that is not hidden.
    sky: f32,
    /// For each of the `sun_directions`, the part of the road here that the sun reaches from there.
    sun: [f32; RAYS],
}

impl Shade {
    /// `line` has a place every `spacing` metres, and is closed.
    fn new(volume: &LightVolume, line: &[Vec3], spacing: f32) -> Self {
        /// So many metres before and after a place count, as eyes take a while.
        const AROUND: f32 = 24.0;
        let light = line.iter().map(|place| {
            let place = *place + Vec3::Y;
            let sun = volume.sun_below(place).unwrap_or([u32::MAX; 2]);
            (volume.open_above(place).unwrap_or(1.0), sun)
        });
        let light: Vec<_> = light.collect();
        let count = ((AROUND / spacing) as usize).min(line.len() / 2);
        let part = 1.0 / (2 * count + 1) as f32;
        let places = line.iter().enumerate().map(|(i, place)| {
            let mut all = Shaded {
                place: *place,
                sky: 0.0,
                sun: [0.0; RAYS],
            };
            for j in 0..=2 * count {
                let (sky, sun) = light[(i + line.len() + j - count) % line.len()];
                all.sky += sky * part;
                for (k, all) in all.sun.iter_mut().enumerate() {
                    *all += (sun[k / 32] >> (k % 32) & 1) as f32 * part;
                }
            }
            all
        });
        Self {
            places: places.collect(),
        }
    }

    /// How much brighter the picture should be for a camera, in steps that double the light. The light of places that
    /// are not on the road is not known.
    fn at(&self, eye: Vec3, light: &Light) -> f32 {
        const FAR: [f32; 2] = [12.0, 30.0];
        let places = self.places.iter();
        let near = places
            .map(|shaded| (shaded.place.distance_squared(eye), shaded))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        near.map_or(0.0, |(distance, shaded)| {
            let known = (FAR[1] - distance.sqrt()) / (FAR[1] - FAR[0]);
            steps(shaded.light(light)) * known.clamp(0.0, 1.0)
        })
    }
}

impl Shaded {
    /// The part of the light on an open field.
    fn light(&self, light: &Light) -> f32 {
        /// The part that comes from a clear sky.
        const SKY: f32 = 0.2;
        let sky = match light.sky {
            Sky::Real { clouds, .. } => SKY + (1.0 - SKY) * clouds.clamp(0.0, 1.0),
            Sky::Even(_) => 1.0,
        };
        let to_sun = light.sun_direction.normalize_or(Vec3::Y);
        // At night, the moon may be anywhere.
        if to_sun.y < 0.0 {
            return self.sky;
        }
        let sun = sun_weights(to_sun).into_iter();
        let sun: f32 = sun.map(|(i, weight)| self.sun[i] * weight).sum();
        self.sky * sky + sun * (1.0 - sky)
    }
}

/// How much brighter the picture is where there is only this part of the light of an open field.
fn steps(light: f32) -> f32 {
    /// Roads with a few shadows are no dark places.
    const OPEN: f32 = 0.6;
    /// How much of the difference eyes make up for. The shade must still look like shade.
    const ADAPTS: f32 = 0.6;
    const MOST: f32 = 1.8;
    (ADAPTS * (OPEN / light.max(0.01)).log2()).clamp(0.0, MOST)
}

/// All plants of a track as pictures, which are drawn where the plants are small. See `Impostor`.
struct Forest {
    /// None if the track has no plants.
    pictures: Option<Model>,
    groups: Vec<Group>,
}

/// Trees that stand close to each other.
struct Group {
    /// Around their roots.
    corners: (Vec3, Vec3),
    /// In `Track::trees`: which model, and which of the places.
    members: Vec<(usize, usize)>,
    /// Whether some of them may be closer than `Forest::NEAR`.
    near: bool,
}

impl Forest {
    /// Trees further away than this are only pictures, in metres. Matches `MODELS_END` in foliage.glsl.
    const NEAR: f32 = 235.0;
    /// The size of the squares in which `Group`s are, in metres.
    const CELL: f32 = 32.0;

    /// `grown` is what `grow_trees` returns for the data.
    fn new(
        renderer: &SceneRenderer,
        data: &TrackData,
        grown: &[Grown],
        pictures: &Pictures,
        log: &mut Vec<String>,
    ) -> Result<Self> {
        let start = Instant::now();
        let mut impostors = Impostors::default();
        let mut cells = BTreeMap::<_, Group>::new();
        let mut known = BTreeMap::new();
        for (number, (tree, (kind, members))) in grown.iter().zip(by_model(&data.trees)).enumerate()
        {
            let plant = impostors.show_model(&tree.model, tree.height);
            known.insert(kind, plant);
            for (place, (i, turned)) in members.into_iter().enumerate() {
                let tree = &data.trees[i];
                impostors.place(stands(tree, turned, plant));
                let cell = (tree.place / Self::CELL).floor().as_ivec3();
                let group = cells.entry((cell.x, cell.z)).or_insert(Group {
                    corners: (tree.place, tree.place),
                    members: Vec::new(),
                    near: false,
                });
                group.corners.0 = group.corners.0.min(tree.place);
                group.corners.1 = group.corners.1.max(tree.place);
                group.members.push((number, place));
            }
        }
        for (kind, members) in by_model(&data.hills) {
            let plant = *known.entry(kind).or_insert_with(|| {
                let (tree, height) = tree(kind.0, kind.1, pictures);
                impostors.show_model(&tree, height)
            });
            for (i, turned) in members {
                impostors.place(stands(&data.hills[i], turned, plant));
            }
        }
        impostors.add_low(&data.model);
        let model = impostors.model();
        let levels = model.textures.iter().flat_map(|texture| &texture.levels);
        log.push(format!(
            "track: {} plants far away as pictures of {}, {} MB, {} ms",
            model.seeds.len(),
            model.materials.len(),
            levels.map(|level| level.len()).sum::<usize>() >> 20,
            start.elapsed().as_millis()
        ));
        Ok(Self {
            pictures: match model.seeds.is_empty() {
                true => None,
                false => Some(Model::new(renderer, &model)?),
            },
            groups: cells.into_values().collect(),
        })
    }

    fn look_from(&mut self, eye: Vec3) {
        for group in &mut self.groups {
            let closest = eye.clamp(group.corners.0, group.corners.1);
            group.near = closest.distance_squared(eye) < Self::NEAR * Self::NEAR;
        }
    }
}

/// As `grow_trees` places it.
fn stands(tree: &PlacedTree, turned: f32, plant: usize) -> Place {
    Place {
        root: tree.place,
        height: tree.height,
        turned,
        plant,
    }
}

/// How many different trees of a species there are.
fn variants(species: Species) -> u32 {
    match species {
        Species::Round | Species::Layered => 4,
        _ => 2,
    }
}

/// For each kind of tree and variant of it, the trees that look like that, and how far each is turned. Which tree
/// stands where depends on the place alone.
fn by_model(trees: &[PlacedTree]) -> BTreeMap<(Species, u32), Vec<(usize, f32)>> {
    let mut models = BTreeMap::<_, Vec<_>>::new();
    for (i, tree) in trees.iter().enumerate() {
        let mut random =
            Random::new(tree.place.x.to_bits() ^ tree.place.z.to_bits().rotate_left(9));
        let variant = (random.next() * variants(tree.species) as f32) as u32;
        let turned = random.between(0.0, std::f32::consts::TAU);
        let list = models.entry((tree.species, variant)).or_default();
        list.push((i, turned));
    }
    models
}

/// The model of a tree, and where trees like that stand.
pub struct Grown {
    pub model: ModelData<'static>,
    /// Of the model, in metres.
    height: f32,
    pub roots: Vec<Mat4>,
}

/// The trees of a track that are more than a part of its own model.
pub fn grow_trees(data: &TrackData, pictures: &Pictures) -> Vec<Grown> {
    let places = by_model(&data.trees);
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
            let roots = places.iter().map(|(tree, turned)| {
                let tree = &data.trees[*tree];
                Mat4::from_translation(tree.place)
                    * Mat4::from_rotation_y(*turned)
                    * Mat4::from_scale(Vec3::splat(tree.height / height))
            });
            roots.collect::<Vec<_>>()
        });
    let roots: Vec<_> = roots.collect();
    let all = grown.into_iter().zip(roots);
    let all = all.map(|((mut model, height), roots)| {
        model.stand_in = height;
        for foliage in &mut model.foliage {
            foliage.stand_in = height;
        }
        Grown {
            model,
            height,
            roots,
        }
    });
    all.collect()
}

/// In metres.
const LINE_SPACING: f32 = 2.0;

fn line_for_light(directory: &Path, layout: Option<&str>) -> Vec<Vec3> {
    places_along(directory, layout, LINE_SPACING, usize::MAX)
}

/// See `bake::light_volume`.
fn light(
    directory: &Path,
    layout: Option<&str>,
    data: &TrackData,
    grown: &[Grown],
    line: &[Vec3],
    most: usize,
    progress: bake::Progress,
) -> (Option<LightVolume>, Vec<String>) {
    let mut models = vec![(&data.model, &[Mat4::IDENTITY][..])];
    models.extend(grown.iter().map(|tree| (&tree.model, &*tree.roots)));
    let name = directory.file_name().unwrap_or_default().to_string_lossy();
    // Each layout has its own light, as it has its own models.
    let name = match layout {
        Some(layout) => format!("track-{name}-{layout}"),
        None => format!("track-{name}"),
    };
    bake::light_volume(&name, &models, line, most, progress)
}

/// Makes the file with the light of a track, if there is none yet, so that `Track::load` finds it. `most` is that of
/// `LightVolume::most_bricks`. Returns whether the track has such light at all, and lines for a log.
pub fn bake_light(
    directory: &Path,
    layout: Option<&str>,
    most: usize,
    progress: bake::Progress,
) -> Result<(bool, Vec<String>)> {
    let line = line_for_light(directory, layout);
    let files = Files::track(directory, layout)?;
    let pictures = Pictures::load();
    let data = files.track_with_plants(&pictures)?;
    let grown = grow_trees(&data, &pictures);
    let (volume, log) = light(directory, layout, &data, &grown, &line, most, progress);
    if let Some(line) = log.iter().find(|line| line.starts_with(bake::NOT_KEPT)) {
        return Err(line.clone().into());
    }
    Ok((volume.is_some(), log))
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
        let line = line_for_light(directory, layout);
        let most = renderer.most_bricks();
        let (volume, lines) = light(directory, layout, &data, &grown, &line, most, &|_| ());
        log.extend(lines.iter().map(|line| format!("track: {line}")));
        let shade = volume.as_ref();
        let shade = shade.map(|volume| Shade::new(volume, &line, LINE_SPACING));
        // Without one, that of an earlier track must go.
        renderer.set_light_volume(volume.unwrap_or_default())?;

        let forest = Forest::new(renderer, &data, &grown, &pictures, &mut log)?;
        let mut trees = Vec::new();
        for tree in grown {
            trees.push((Model::new(renderer, &tree.model)?, tree.roots));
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
            forest,
            masts,
            lamps,
            shade: shade.unwrap_or_default(),
        };
        Ok((track, log))
    }

    /// The lamps of the track.
    pub fn lamps(&self) -> &[Lamp] {
        &self.lamps
    }

    /// Chooses which trees are drawn in detail. Must be called before the first `instances`, and whenever the camera
    /// has moved.
    pub fn look_from(&mut self, eye: Vec3) {
        self.forest.look_from(eye);
    }

    /// What to add to `Light::exposure` for a camera at a place.
    pub fn exposure(&self, eye: Vec3, light: &Light) -> f32 {
        self.shade.at(eye, light)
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
        let still = |model, root: &Mat4| Instance {
            model,
            root: *root,
            transforms: &[Mat4::IDENTITY],
            fixed: true,
            lenses,
            show: Show::Usual,
        };
        let mut instances = vec![track];
        let masts = self.masts.iter().filter(|_| lamps);
        for (model, roots) in masts {
            instances.extend(roots.iter().map(|root| still(model, root)));
        }
        let pictures = self.forest.pictures.iter();
        instances.extend(pictures.map(|model| still(model, &Mat4::IDENTITY)));
        for group in self.forest.groups.iter().filter(|group| group.near) {
            instances.extend(group.members.iter().map(|(model, place)| {
                let (model, roots) = &self.trees[*model];
                still(model, &roots[*place])
            }));
        }
        instances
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
pub const LENSES: [f32; 5] = [2.5, 0.12, 1.4, 4.0, 2e-3];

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
        let eye = state.camera.eye.into();
        self.track.look_from(eye);
        let mut light = Light {
            sun_direction: match Vec3::from(state.sun) {
                Vec3::ZERO => Light::default().sun_direction,
                sun => sun,
            },
            sky: state.weather.map_or(Sky::SUMMER, |weather| Sky::Real {
                haze: weather.haze,
                clouds: weather.clouds,
            }),
            ..Default::default()
        };
        light.exposure = self.track.exposure(eye, &light);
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
            light,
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

#[cfg(test)]
mod tests {
    use acvk_renderer::volume::sun_directions;

    use super::*;

    #[test]
    fn eyes_get_used_to_the_shade_of_a_wood() {
        assert_eq!((steps(1.0), steps(0.6)), (0.0, 0.0));
        assert!(steps(0.05) > 1.5 && steps(0.3) < steps(0.1) && steps(0.0) < 2.0);

        // The sun only comes from one side.
        let mut sun = [0.0; RAYS];
        for (sun, direction) in sun.iter_mut().zip(sun_directions()) {
            *sun = f32::from(direction.x > 0.0);
        }
        let shade = Shade {
            places: vec![Shaded {
                place: Vec3::ZERO,
                sky: 0.4,
                sun,
            }],
        };
        let light = |sun_direction: Vec3, clouds: f32| Light {
            sun_direction,
            sky: Sky::Real { haze: 0.0, clouds },
            ..Default::default()
        };
        let (left, right) = (Vec3::new(-1.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 0.0));
        let eye = Vec3::Y * 1.5;
        assert_eq!(shade.at(eye, &light(right, 0.0)), 0.0);
        let dark = shade.at(eye, &light(left, 0.0));
        assert!(dark > 1.0);
        // The light of clouds comes from everywhere.
        let gray = shade.at(eye, &light(left, 1.0));
        assert!(gray > 0.0 && gray < dark);
        assert_eq!(shade.at(Vec3::Z * 40.0, &light(left, 0.0)), 0.0);
        assert_eq!(Shade::default().at(eye, &light(left, 0.0)), 0.0);
    }

    #[test]
    fn a_volume_without_bricks_is_open() {
        let line = [Vec3::ZERO, Vec3::X * 2.0, Vec3::X * 4.0];
        let shade = Shade::new(&LightVolume::default(), &line, 2.0);
        assert_eq!(shade.places.len(), 3);
        assert_eq!(shade.at(Vec3::ZERO, &Light::default()), 0.0);
    }
}
