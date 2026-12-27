//! The car on the track, placed by the transforms that the app puts into shared memory.

use std::env;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Instant;

use acvk_content::world::World;
use acvk_renderer::ash::vk;
use acvk_renderer::{Device, Image, Result, SceneRenderer, Settings};
use acvk_state::{Reader, State};

use crate::log;

struct Config {
    track: PathBuf,
    layout: Option<String>,
    car: PathBuf,
    skin: Option<String>,
    settings: Settings,
}

/// Set if the scene is what we show.
static CONFIG: OnceLock<Config> = OnceLock::new();
/// Set as soon as the app has written a state.
static SOURCE: OnceLock<Mutex<Source>> = OnceLock::new();

struct Source {
    reader: Reader,
    last: State,
}

/// Reads `$ACVK_TRACK` and `$ACVK_CAR`, directories of the AC install, `$ACVK_LAYOUT`,
/// `$ACVK_SKIN`, `$ACVK_REFLECTIONS` and `$ACVK_TEMPORAL`, which is 1 to blend each picture with the earlier ones.
pub fn configure() -> Result<()> {
    let directory = |name| {
        let path = PathBuf::from(env::var_os(name).ok_or(format!("{name} is not set"))?);
        if path.is_dir() {
            Ok(path)
        } else {
            Err(format!("{name}: no directory {}", path.display()))
        }
    };
    let name = |name| env::var(name).ok().filter(|value| !value.is_empty());
    let mut settings = Settings::default();
    match env::var("ACVK_REFLECTIONS").as_deref() {
        Err(_) | Ok("") => {}
        Ok("sky") => {
            (settings.probe_sides, settings.car_sides, settings.mirrors) = (0, 0, 0);
        }
        Ok(other) => return Err(format!("ACVK_REFLECTIONS: {other:?} is not sky").into()),
    }
    settings.temporal = env::var("ACVK_TEMPORAL").is_ok_and(|value| value == "1");
    let config = Config {
        settings,
        track: directory("ACVK_TRACK")?,
        layout: name("ACVK_LAYOUT"),
        car: directory("ACVK_CAR")?,
        skin: name("ACVK_SKIN"),
    };
    CONFIG
        .set(config)
        .map_err(|_| "configured twice".to_string())?;
    log!("scene: waiting for the app's transforms");
    Ok(())
}

pub fn configured() -> bool {
    CONFIG.get().is_some()
}

/// False while we wait for the app's first transforms. Until then, its own scene stays.
pub fn ready() -> bool {
    if !configured() || SOURCE.get().is_some() {
        return true;
    }
    let Ok(reader) = Reader::open() else {
        return false;
    };
    let Some(last) = reader.read() else {
        return false;
    };
    let source = Mutex::new(Source { reader, last });
    if SOURCE.set(source).is_ok() {
        log!(
            "scene: the app's transforms start at its frame {}",
            last.frame
        );
    }
    true
}

pub struct Scene {
    renderer: SceneRenderer,
    world: World,
    state: State,
}

impl Scene {
    /// Loads the models, which takes seconds.
    pub fn new(vulkan: &Arc<Device>, format: vk::Format, extent: vk::Extent2D) -> Result<Self> {
        let config = CONFIG.get().ok_or("not configured")?;
        let start = Instant::now();
        let mut renderer = SceneRenderer::with_settings(vulkan, format, extent, config.settings)?;
        let (world, lines) = World::load(
            &mut renderer,
            &config.track,
            config.layout.as_deref(),
            &config.car,
            config.skin.as_deref(),
        )?;
        for line in lines {
            log!("scene: {line}");
        }
        log!("scene: loaded in {} ms", start.elapsed().as_millis());
        Ok(Self {
            renderer,
            world,
            state: current()?,
        })
    }

    /// Takes over the app's transforms of this frame.
    pub fn prepare(&mut self, extent: vk::Extent2D) -> Result<()> {
        self.state = current()?;
        self.renderer.resize(extent)
    }

    pub fn record(&mut self, commands: vk::CommandBuffer, image: &Image) -> Result<()> {
        let view = self.world.view(&self.state);
        self.renderer.set_wind(view.wind);
        self.renderer.set_wetness(view.wetness);
        self.renderer.set_lamps(view.lamps.clone());
        self.renderer.record(
            commands,
            image,
            &view.camera,
            &view.light,
            &view.instances,
            true,
        )
    }
}

/// The app's latest valid state.
fn current() -> Result<State> {
    let source = SOURCE.get().ok_or("no transforms yet")?;
    let mut source = source.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(state) = source.reader.read() {
        source.last = state;
    }
    Ok(source.last)
}
