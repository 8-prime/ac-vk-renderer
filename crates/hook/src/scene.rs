//! The cars on the track, placed by the game's states. They are loaded beside the running game.

use std::collections::HashSet;
use std::env;
use std::path::PathBuf;
use std::sync::OnceLock;

use acvk_content::loader::{Loaded, Loader, News, Outside, Plan};
use acvk_renderer::ash::vk;
use acvk_renderer::{Adapter, Image, Result, Settings};
use acvk_state::{Look, State};

use crate::{log, share, source};

struct Config {
    track: PathBuf,
    layout: Option<String>,
    /// Of all cars.
    cars: PathBuf,
    settings: Settings,
    /// The app stands still while we load, so that our picture is there from the first frame with a state on. For
    /// tests.
    wait: bool,
}

/// Set if the scene is what we show.
static CONFIG: OnceLock<Config> = OnceLock::new();

/// Reads `$ACVK_TRACK`, a directory in the `content/tracks` of the AC install, `$ACVK_LAYOUT`, `$ACVK_LOAD`,
/// `$ACVK_REFLECTIONS` and `$ACVK_TEMPORAL`, which is 1 to blend each picture with the earlier ones. The game's states
/// say which cars there are. Their directories are in `content/cars`.
pub fn configure() -> Result<()> {
    let directory = |name: &str, path: PathBuf| {
        if path.is_dir() {
            Ok(path)
        } else {
            Err(format!("{name}: no directory {}", path.display()))
        }
    };
    let track = env::var_os("ACVK_TRACK").ok_or("ACVK_TRACK is not set")?;
    let track = directory("ACVK_TRACK", track.into())?;
    let content = track.parent().and_then(|tracks| tracks.parent());
    let cars = content.ok_or("ACVK_TRACK: not in AC's content")?;
    let cars = directory("ACVK_TRACK", cars.join("cars"))?;
    let mut settings = Settings::default();
    match env::var("ACVK_REFLECTIONS").as_deref() {
        Err(_) | Ok("") => {}
        Ok("sky") => {
            (settings.probe_sides, settings.car_sides, settings.mirrors) = (0, 0, 0);
        }
        Ok(other) => return Err(format!("ACVK_REFLECTIONS: {other:?} is not sky").into()),
    }
    let wait = match env::var("ACVK_LOAD").as_deref() {
        Err(_) | Ok("") => false,
        Ok("wait") => true,
        Ok(other) => return Err(format!("ACVK_LOAD: {other:?} is not wait").into()),
    };
    settings.temporal = env::var("ACVK_TEMPORAL").is_ok_and(|value| value == "1");
    let config = Config {
        track,
        cars,
        settings,
        wait,
        layout: env::var("ACVK_LAYOUT").ok().filter(|name| !name.is_empty()),
    };
    CONFIG
        .set(config)
        .map_err(|_| "configured twice".to_string())?;
    log!("scene: waiting for the app");
    Ok(())
}

pub fn configured() -> bool {
    CONFIG.get().is_some()
}

/// Whether the app has to stand still until our scene is there.
pub fn waits() -> bool {
    CONFIG.get().is_some_and(|config| config.wait)
}

/// The scene on its way. Dropping it stops that.
pub struct Coming(Loader);

impl Coming {
    pub fn start(adapter: Adapter, format: vk::Format, extent: vk::Extent2D) -> Result<Self> {
        let config = CONFIG.get().ok_or("not configured")?;
        let plan = Plan {
            track: config.track.clone(),
            layout: config.layout.clone(),
            cars: config.cars.clone(),
            settings: config.settings,
            format,
            extent,
        };
        let mut started = false;
        let state = move || {
            let state = source::current()?;
            if !std::mem::replace(&mut started, true) {
                let frame = state.frame;
                log!("scene: the app's states start at its frame {frame}");
            }
            Some(state)
        };
        let outside = Outside {
            device: Box::new(move || share::vulkan_device(adapter)),
            state: Box::new(state),
            log: Box::new(|line| log!("scene: {line}")),
        };
        log!("scene: loading, the app goes on meanwhile");
        Loader::start(plan, outside).map(Self)
    }

    /// The scene once it is there. With `wait`, that is as soon as the app has told a state.
    pub fn poll(self, wait: bool) -> Result<std::result::Result<Scene, Self>> {
        let wait = wait && source::current().is_some_and(|s| s.cars.iter().any(|c| c.is_present()));
        let news = match wait {
            true => Some(self.0.wait()),
            false => self.0.news(),
        };
        match news {
            None => Ok(Err(self)),
            Some(News::World(loaded)) => Ok(Ok(Scene {
                loaded: *loaded,
                loader: self.0,
                state: current()?,
                wanted: HashSet::new(),
            })),
            Some(News::Failed(error)) => Err(error.into()),
            Some(News::Car(..)) => Err("a car before the scene".into()),
        }
    }
}

pub struct Scene {
    loaded: Loaded,
    /// For cars that come later.
    loader: Loader,
    state: State,
    /// What we have asked the loader for.
    wanted: HashSet<Look>,
}

impl Scene {
    pub fn device(&self) -> &std::sync::Arc<acvk_renderer::Device> {
        self.loaded.renderer.device()
    }

    /// Milliseconds on the GPU for each pass of the frame before the last one, which must be done.
    pub fn times(&self) -> Option<Vec<(&'static str, f64)>> {
        self.loaded.renderer.times_of(1).ok()
    }

    /// Takes over the app's state of this frame.
    pub fn prepare(&mut self, extent: vk::Extent2D) -> Result<()> {
        self.state = current()?;
        let world = &mut self.loaded.world;
        for look in world.missing(&self.state) {
            // It is not drawn until it is there. The app's own picture is gone by now.
            if self.wanted.insert(look) {
                log!("scene: a new car: {:?} {:?}", look.id, look.skin);
                self.loader.want(look);
            }
        }
        loop {
            let wait = waits() && !world.missing(&self.state).is_empty();
            let news = match wait {
                true => Some(self.loader.wait()),
                false => self.loader.news(),
            };
            let Some(news) = news else {
                break;
            };
            match news {
                News::Car(look, model) => world.add(*look, model),
                News::Failed(error) => return Err(error.into()),
                News::World(_) => return Err("two scenes".into()),
            }
        }
        self.loaded.renderer.resize(extent)
    }

    pub fn record(&mut self, commands: vk::CommandBuffer, image: &Image) -> Result<()> {
        let Loaded { renderer, world } = &mut self.loaded;
        world.record(renderer, commands, image, &self.state, true)
    }
}

/// The app's latest valid state.
fn current() -> Result<State> {
    source::current().ok_or_else(|| "no state yet".into())
}
