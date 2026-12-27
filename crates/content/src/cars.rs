//! Cars in GPU memory: one model for each combination of a car and a skin, with simpler ones for when it is far away.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use acvk_renderer::scene::ModelData;
use acvk_renderer::{Model, Part, SceneRenderer, SharedTexture, Uploader};
use acvk_state::{Car, Look, Name, Pose, Transform};
use glam::Mat4;

use crate::kn5::Kn5;
use crate::lamps::CarLamps;
use crate::models::{CarData, Origin, TextureName, car_models, read, read_skin};
use crate::pose::{Binding, Parts};
use crate::world::{describe, shade_car};
use crate::{Result, lod};

/// In the order of `acvk_state::Car::wheels`.
const WHEELS: [&str; 4] = ["LF", "RF", "LR", "RR"];
/// Up to how far from the camera each of a car's models is good enough, in metres. The last one has no limit. AC has
/// such numbers for each car, but most are encrypted.
const REACHES: [f32; 3] = [15.0, 45.0, 200.0];
/// That is for this vertical field of view, in radians.
pub const USUAL_FOV: f32 = 0.98;

/// The look of a car directory and one of its skins.
pub fn look(car: &Path, skin: Option<&str>) -> Result<Look> {
    let id = car.file_name().and_then(|name| name.to_str());
    let name = |text| Name::new(text).ok_or_else(|| format!("too long: {text}"));
    Ok(Look {
        id: name(id.ok_or("not a car directory")?)?,
        skin: name(skin.unwrap_or_default())?,
    })
}

pub struct CarModel {
    /// Never empty.
    levels: Vec<Level>,
    pub(crate) lamps: CarLamps,
}

/// One of the car's files.
struct Level {
    /// Its place in the list of files, as some may have failed.
    number: usize,
    model: Model,
    /// As in the file.
    transforms: Vec<Mat4>,
    /// Parents come before their children.
    wheels: Vec<WheelPart>,
    parts: Parts,
}

struct WheelPart {
    /// In `WHEELS`.
    wheel: usize,
    node: usize,
    /// From the parent to the root.
    above: Vec<usize>,
    /// Tyre, rim and brake disc do. The brake caliper and other parts only follow the steering.
    rolls: bool,
}

impl WheelPart {
    fn find(model: &ModelData) -> Vec<Self> {
        let parts = model.nodes.iter().enumerate().filter_map(|(node, data)| {
            let (kind, wheel) = data.name.rsplit_once('_')?;
            let wheel = WHEELS.iter().position(|name| *name == wheel)?;
            let rolls = match kind {
                "WHEEL" | "DISC" => true,
                "SUSP" => false,
                _ => return None,
            };
            let parents = std::iter::successors(data.parent, |i| model.nodes[*i].parent);
            Some(Self {
                wheel,
                node,
                above: parents.collect(),
                rolls,
            })
        });
        parts.collect()
    }
}

impl CarModel {
    /// The level for a distance in metres, seen with `USUAL_FOV`. Close to a limit, the last one stays.
    pub(crate) fn level(&self, distance: f32, last: Option<usize>) -> usize {
        let wanted = |distance: f32| REACHES.iter().filter(|reach| distance > **reach).count();
        // Of the levels that there are, the simplest that is good enough.
        let best = |number: usize| {
            let good = self.levels.iter().rposition(|level| level.number <= number);
            good.unwrap_or(0)
        };
        let (low, high) = (best(wanted(distance * 0.95)), best(wanted(distance * 1.05)));
        last.map_or_else(|| best(wanted(distance)), |last| last.clamp(low, high))
    }

    pub(crate) fn model(&self, level: usize) -> &Model {
        &self.levels[level].model
    }

    /// The best model stands as the game's nodes do, and shows what they show. `binding` is that of the last time for the
    /// same car, or `None`.
    pub(crate) fn follow(
        &self,
        car: &Car,
        pose: &Pose,
        binding: &mut Option<Binding>,
    ) -> (Vec<Mat4>, Vec<Part>) {
        let level = &self.levels[0];
        let known = binding.take();
        let known = known.filter(|known| Arc::ptr_eq(&known.skeleton, &pose.skeleton));
        let known = known.unwrap_or_else(|| level.parts.bind(&pose.skeleton, level.number));
        let mut transforms = level.transforms.clone();
        let body = Mat4::from_cols_array(&car.body);
        let parts = level.parts.move_to(&known, pose, &body, &mut transforms);
        *binding = Some(known);
        (transforms, parts)
    }

    /// The transforms of a level's nodes, with the wheels where the state has them.
    pub(crate) fn pose(&self, level: usize, car: &Car) -> Vec<Mat4> {
        let level = &self.levels[level];
        let mut transforms = level.transforms.clone();
        let from_world = Mat4::from_cols_array(&car.body).inverse();
        for part in &level.wheels {
            let roll = if part.rolls {
                car.rolled[part.wheel]
            } else {
                0.0
            };
            let roll = Mat4::from_rotation_x(roll);
            let hub = &car.wheels[part.wheel];
            transforms[part.node] = if *hub == Transform::default() {
                transforms[part.node] * roll
            } else {
                let above = part.above.iter();
                let parent = above.fold(Mat4::IDENTITY, |below, i| transforms[*i] * below);
                parent.inverse() * from_world * Mat4::from_cols_array(hub) * roll
            };
        }
        transforms
    }
}

/// Loads cars, each file and texture once. It may work in another thread than the renderer.
pub struct Garage {
    uploader: Uploader,
    /// `content/cars`.
    directory: PathBuf,
    known: HashMap<Name, Known>,
    /// The files of the last car, as the next one may be the same with another skin.
    files: Option<(Name, Vec<Vec<u8>>)>,
}

/// What different skins of a car have in common.
struct Known {
    /// With any skin.
    model: Arc<CarModel>,
    /// Those that are not from a skin.
    textures: HashMap<TextureName, SharedTexture>,
}

impl Garage {
    /// `directory` is `content/cars`.
    pub fn new(renderer: &SceneRenderer, directory: &Path) -> Self {
        Self {
            uploader: renderer.uploader(),
            directory: directory.into(),
            known: HashMap::new(),
            files: None,
        }
    }

    /// Adds lines to a log.
    pub fn load(&mut self, look: &Look, log: &mut Vec<String>) -> Result<Arc<CarModel>> {
        let start = std::time::Instant::now();
        let id = directory_name(&look.id)?;
        let skin = directory_name(&look.skin)?;
        let directory = self.directory.join(id);
        let files = match self.files.take() {
            Some((name, files)) if name == look.id => files,
            _ => {
                let models = car_models(&directory)?;
                models
                    .iter()
                    .map(|path| read(path))
                    .collect::<Result<_>>()?
            }
        };
        let skin_textures = match skin {
            "" => HashMap::new(),
            // The game goes on without it, too.
            skin => read_skin(&directory, skin).unwrap_or_else(|error| {
                log.push(format!("car {id}: no skin: {error}"));
                HashMap::new()
            }),
        };
        let known = self.known.get(&look.id);
        let mut textures = known.map_or_else(HashMap::new, |known| known.textures.clone());
        let known = known.map(|known| &*known.model);
        let mut upload = |data: &mut CarData| self.textures(data, &mut textures);

        let best = Kn5::parse(&files[0])?;
        if best.rest > 0 {
            let rest = best.rest;
            log.push(format!(
                "car {id}: {rest} bytes after its model are not read. It may be protected and look scrambled"
            ));
        }
        let mut levels = Vec::new();
        let mut lamps = CarLamps::default();
        for (number, file) in files.iter().enumerate() {
            let what = if number == 0 {
                format!("car {id} {skin}")
            } else {
                format!("car {id}, simpler model {number}")
            };
            let mut load = || -> Result<Level> {
                let other;
                let kn5 = match number {
                    0 => &best,
                    _ => {
                        other = Kn5::parse(file)?;
                        &other
                    }
                };
                let mut data = CarData::new(kn5, number, &best, &skin_textures);
                if known.is_none() {
                    lod::add(&mut data.model);
                    log.push(describe(&what, &data.model));
                    let name = match number {
                        0 => id.to_string(),
                        _ => format!("{id}-{number}"),
                    };
                    log.extend(shade_car(Path::new(&name), &mut data.model));
                }
                log.extend(
                    data.remarks
                        .iter()
                        .map(|remark| format!("{what}: {remark}")),
                );
                let shared = upload(&mut data)?;
                let same = known.map(|known| known.levels.iter().find(|l| l.number == number));
                let model = match same {
                    Some(same) => {
                        let same = same.ok_or("failed before")?;
                        self.uploader.painted(&same.model, &data.model, &shared)?
                    }
                    None => self.uploader.model(&data.model, &shared)?,
                };
                if number == 0 {
                    lamps = CarLamps::find(&data.model);
                }
                Ok(Level {
                    number,
                    transforms: model.transforms(),
                    model,
                    wheels: WheelPart::find(&data.model),
                    parts: Parts::new(&data.model, std::mem::take(&mut data.meshes)),
                })
            };
            match load() {
                Ok(level) => levels.push(level),
                // The better one before it takes its place.
                Err(error) if number > 0 => log.push(format!("{what}: {error}")),
                Err(error) => return Err(format!("{what}: {error}").into()),
            }
        }
        let time = start.elapsed().as_millis();
        log.push(format!("car {id} {skin}: loaded in {time} ms"));
        let model = Arc::new(CarModel { levels, lamps });
        textures.retain(|name, _| name.origin != Origin::Skin);
        let known = self.known.entry(look.id).or_insert_with(|| Known {
            model: model.clone(),
            textures: HashMap::new(),
        });
        known.textures = textures;
        self.files = Some((look.id, files));
        Ok(model)
    }

    /// Frees the files of the last car. To be called when no others are expected for now.
    pub fn rest(&mut self) {
        self.files = None;
    }

    /// Takes the textures out of a model, and uploads those that are not known.
    fn textures(
        &self,
        data: &mut CarData,
        known: &mut HashMap<TextureName, SharedTexture>,
    ) -> Result<Vec<SharedTexture>> {
        let textures = std::mem::take(&mut data.model.textures);
        let new = data.textures.iter().zip(textures);
        let new = new.filter(|(name, _)| !known.contains_key(name));
        let (names, textures): (Vec<_>, Vec<_>) = new.unzip();
        let uploaded = self.uploader.textures(&textures)?;
        known.extend(names.into_iter().cloned().zip(uploaded));
        Ok(data
            .textures
            .iter()
            .map(|name| known[name].clone())
            .collect())
    }
}

/// The names come from the game, and online from other people: do not leave the directory.
fn directory_name(name: &Name) -> Result<&str> {
    let text = name.as_str().ok_or("a name that is not UTF-8")?;
    if text.contains(['/', '\\', ':']) || matches!(text, "." | "..") {
        return Err(format!("{text:?} is not the name of a directory").into());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_in_their_directory() {
        let check = |text: &str| directory_name(&Name::new(text).unwrap()).map(String::from);
        assert_eq!(check("ks_audi_r8").unwrap(), "ks_audi_r8");
        for bad in ["..", ".", "../x", "a\\b", "C:"] {
            assert!(check(bad).is_err(), "{bad}");
        }
    }
}
