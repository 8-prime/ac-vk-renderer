//! Draws models in the light of the sun and the sky.

use std::sync::Arc;

use ash::vk;
use glam::Vec3;

use crate::culling::Statistics;
use crate::environment::Environment;
use crate::frame::{Instance, MAX_PROBES};
use crate::lens::Lens;
use crate::passes::{Passes, Timer, Work};
use crate::scene::{Camera, Lamps, Light, Wind};
use crate::storage::Storage;
use crate::view::{SceneView, ViewPipelines};
use crate::volume::LightVolume;
use crate::{Device, Image, Result, Uploader};

/// Trades quality for speed.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// Samples per pixel: 1 or 4.
    pub samples: u32,
    /// Width and height of the shadow map of each cascade.
    pub shadow_size: u32,
    /// From this distance on, in metres, nothing is in the sun's shadow. Two maps are enough for less than 500 m, and
    /// all others have four.
    pub shadow_reach: f32,
    /// At night, the closest lamps throw shadows.
    pub lamp_shadows: bool,
    /// How many pixels a simpler version of a mesh may be off.
    pub lod_error: f32,
    /// Leaves are not drawn smaller than so many pixels. Far away, fewer and larger ones take their place.
    pub leaf_size: f32,
    /// Trees and bushes that are smaller than so many pixels are drawn as pictures of them.
    pub plant_size: f32,
    /// How far from the camera there are blades of grass, in metres.
    pub grass_reach: f32,
    /// Leave out what is hidden behind other things. Only tests turn this off.
    pub occlusion_culling: bool,
    pub occlusion: Occlusion,
    /// Blend each picture with the earlier ones. Fine things flicker less, but it needs memory and time, and fast
    /// things get a bit softer.
    pub temporal: bool,
    /// Each frame captures so many sides of the cubes that reflections come from, until all are done.
    pub probe_sides: u32,
    /// Each frame draws so many of the 6 sides of what a car reflects of its surroundings. 0 leaves the car with
    /// the reflections that all things have.
    pub car_sides: u32,
    /// Each frame draws the pictures of so many of the car's mirrors that are in view. 0 leaves them with the
    /// reflections that all things have.
    pub mirrors: u32,
    /// Wet roads mirror what the picture shows, and not only the closest captured places.
    pub screen_reflections: bool,
    /// The part of the light that spreads around bright things, as in any lens.
    pub glow: f32,
    pub output: Output,
}

/// How well the renderer finds corners and gaps that the light of the sky does not reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occlusion {
    Off,
    Fast,
    Fine,
}

/// What ends up in the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Scene,
    /// The world's normals from the depth pre-pass, from 0 to 1. To look for errors.
    Normals,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            samples: 4,
            shadow_size: 2048,
            shadow_reach: 2000.0,
            lamp_shadows: true,
            lod_error: 0.5,
            leaf_size: 5.0,
            plant_size: 900.0,
            grass_reach: 250.0,
            occlusion_culling: true,
            occlusion: Occlusion::Fast,
            temporal: false,
            probe_sides: 1,
            car_sides: 1,
            mirrors: 1,
            screen_reflections: true,
            glow: 0.04,
            output: Output::Scene,
        }
    }
}

/// Draws into images of one format, and of one size at a time. Submissions that use the same renderer must go to
/// the same queue in the order in which they were recorded; they may overlap.
pub struct SceneRenderer {
    pub(crate) device: Arc<Device>,
    /// Shared with the models.
    pub(crate) storage: Arc<Storage>,
    view: SceneView,
    environment: Environment,
    timer: Timer,
    wind: Wind,
    format: vk::Format,
}

impl SceneRenderer {
    pub fn new(device: &Arc<Device>, format: vk::Format, extent: vk::Extent2D) -> Result<Self> {
        Self::with_settings(device, format, extent, Settings::default())
    }

    pub fn with_settings(
        device: &Arc<Device>,
        format: vk::Format,
        extent: vk::Extent2D,
        settings: Settings,
    ) -> Result<Self> {
        let storage = Storage::new(device)?;
        let environment = Environment::new(device, &storage, &settings)?;
        let layouts = environment.layouts();
        let pipelines = ViewPipelines::new(device, layouts, format, &settings)?;
        Ok(Self {
            device: device.clone(),
            view: SceneView::new(device, &storage, layouts, &pipelines, extent, settings)?,
            environment,
            timer: Timer::new(device)?,
            wind: Wind::default(),
            format,
            storage,
        })
    }

    /// Loads models for this renderer, also in other threads and while it draws.
    pub fn uploader(&self) -> Uploader {
        Uploader::new(&self.device, &self.storage)
    }

    pub fn device(&self) -> &Arc<Device> {
        &self.device
    }

    /// Of the images that it draws into.
    pub fn format(&self) -> vk::Format {
        self.format
    }

    pub fn extent(&self) -> vk::Extent2D {
        self.view.extent()
    }

    /// For images of another size from now on. Waits until the GPU is idle.
    pub fn resize(&mut self, extent: vk::Extent2D) -> Result<()> {
        self.view.resize(extent)
    }

    /// From the next frame on. There is none at first.
    pub fn set_wind(&mut self, wind: Wind) {
        self.wind = wind;
    }

    /// From the next frame on. 0 is a dry track, at 0.5 it is damp, and at 1 much of it has puddles.
    pub fn set_wetness(&mut self, wetness: f32) {
        self.environment.wetness = wetness.clamp(0.0, 1.0);
    }

    /// All lamps from the next frame on. There are none at first. More than 256 close to the camera are too many: then
    /// the farthest are left out.
    pub fn set_lamps(&mut self, lamps: Lamps) {
        self.environment.set_lamps(lamps);
    }

    /// The most places that `set_probes` takes.
    pub const MAX_PROBES: usize = MAX_PROBES;

    /// Captures what is around these places, for reflections. That takes some frames, nearest first.
    /// Without any, surfaces reflect the sky alone. Waits until the GPU is idle.
    pub fn set_probes(&mut self, places: &[Vec3]) -> Result<()> {
        self.device.wait_idle()?;
        self.environment.set_probes(places)
    }

    /// See `LightVolume::most_bricks`.
    pub fn most_bricks(&self) -> usize {
        LightVolume::most_bricks(&self.device)
    }

    /// Sets what is known about the light around a track. Without it, the renderer takes every place to be on an
    /// open field. Waits until the GPU is idle.
    pub fn set_light_volume(&mut self, volume: LightVolume) -> Result<()> {
        self.device.wait_idle()?;
        self.environment.set_volume(volume)
    }

    /// The next frame captures so many probes at once, those that are the closest to its camera.
    pub fn catch_up(&mut self, probes: usize) {
        self.environment.catch_up(probes);
    }

    /// How many probes are still to be captured.
    pub fn missing_probes(&self) -> usize {
        self.environment.missing_probes()
    }

    /// Milliseconds on the GPU for each pass of the last frame, which must be done.
    pub fn times(&self) -> Result<Vec<(&'static str, f64)>> {
        self.times_of(0)
    }

    /// Like `times`, for the frame that was recorded `age` frames before the last one. Works for
    /// ages up to 3.
    pub fn times_of(&self, age: u32) -> Result<Vec<(&'static str, f64)>> {
        self.timer.read(age)
    }

    /// How often shaders ran in each pass, for the same frames as `times_of`. Unlike times, this is about the same
    /// on every device. Empty without `DeviceOptions::count_work`.
    pub fn work_of(&self, age: u32) -> Result<Vec<(&'static str, Work)>> {
        self.timer.work(age)
    }

    /// What the last frame drew. It must be done.
    pub fn statistics(&self) -> Result<Statistics> {
        self.statistics_of(0)
    }

    /// Like `statistics`, for an earlier frame as in `times_of`.
    pub fn statistics_of(&self, age: u32) -> Result<Statistics> {
        self.view.statistics(age)
    }

    /// Replaces the whole image, which must have the renderer's format and size. It ends in the
    /// `GENERAL` layout and, if `shared`, is released to the other API. The models must live
    /// until the commands are done.
    pub fn record(
        &mut self,
        commands: vk::CommandBuffer,
        image: &Image,
        camera: &Camera,
        light: &Light,
        instances: &[Instance],
        shared: bool,
    ) -> Result<()> {
        if image.extent != self.view.extent() {
            return Err("the image does not have the renderer's size".into());
        }
        self.storage.begin_frame();
        let device = self.device.clone();
        let aspect = image.extent.width as f32 / image.extent.height as f32;
        let lens = Lens::of(camera, aspect);
        self.environment
            .prepare(light, &lens, image.extent.height, instances)?;
        self.timer.advance();
        let mut passes = Passes::new(&device, commands, &self.timer);
        let lighting = self.environment.lighting(light);
        let frame = self
            .view
            .upload(&mut passes, &lens, &lighting, &self.wind, instances)?;
        self.environment
            .record(&mut passes, frame, light, &self.wind, instances)?;
        let lighting = self.environment.lighting(light);
        self.view.draw(&mut passes, &lighting);
        self.view.output(&mut passes, image, shared);
        self.view.culling.read_back(&mut passes);
        let names = passes.names();
        self.timer.finish(names);
        Ok(())
    }
}
