//! A car on a track, placed as the game says.

use std::path::Path;

use acvk_renderer::scene::{Camera, Light};
use acvk_renderer::{Instance, Model, SceneRenderer};
use acvk_state::{Car, State, Transform};
use glam::{Mat4, Vec3};

use crate::Result;
use crate::ai_line::AiLine;
use crate::models::Files;

/// In the order of `acvk_state::Car::wheels`.
const WHEELS: [&str; 4] = ["LF", "RF", "LR", "RR"];

pub struct World {
    track: Model,
    track_transforms: Vec<Mat4>,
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
    pub instances: [Instance<'a>; 2],
}

/// Places along the line that the game's own drivers take, where a renderer should capture what
/// surfaces reflect. None if the track has no such line.
pub fn reflection_places(track: &Path) -> Vec<Vec3> {
    /// In metres, for tracks that are not too long for it.
    const SPACING: f32 = 40.0;
    /// About where a car's body is.
    const HEIGHT: f32 = 1.0;
    let line = std::fs::read(track.join("ai/fast_lane.ai"));
    let Some(line) = line.ok().and_then(|data| AiLine::parse(&data).ok()) else {
        return Vec::new();
    };
    let count = (line.length() / SPACING) as usize;
    let count = count.clamp(1, SceneRenderer::MAX_PROBES);
    let step = line.length() / count as f32;
    let place = |i: usize| line.at(i as f32 * step) + Vec3::Y * HEIGHT;
    (0..count).map(place).collect()
}

impl World {
    /// Also returns lines for a log.
    pub fn load(
        renderer: &mut SceneRenderer,
        track_directory: &Path,
        car: &Path,
        skin: Option<&str>,
    ) -> Result<(Self, Vec<String>)> {
        let mut log = Vec::new();
        let mut load = |what: &str, files: Files| -> Result<Model> {
            let (data, remarks) = files.model()?;
            log.push(format!(
                "{what}: {} meshes, {} triangles, {} textures",
                data.meshes.len(),
                data.triangles(),
                data.textures.len()
            ));
            log.extend(remarks.iter().map(|remark| format!("{what}: {remark}")));
            Model::new(renderer, &data)
        };
        let track = load("track", Files::track(track_directory)?)?;
        let car = load("car", Files::car(car, skin)?)?;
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
            track_transforms: track.transforms(),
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
            instances: [
                Instance {
                    model: &self.track,
                    root: Mat4::IDENTITY,
                    transforms: &self.track_transforms,
                    fixed: true,
                },
                Instance {
                    model: &self.car,
                    root: body,
                    transforms: &self.car_transforms,
                    fixed: false,
                },
            ],
        }
    }
}
