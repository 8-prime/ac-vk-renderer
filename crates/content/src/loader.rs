//! Loads a world in a thread of its own, so that the game goes on meanwhile, and later the cars that join.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use acvk_renderer::ash::vk;
use acvk_renderer::{Commands, Device, Image, ImageDesc, SceneRenderer, Settings};
use acvk_state::{Look, Name, State};

use crate::Result;
use crate::cars::{CarModel, Garage};
use crate::world::{Track, World, reflection_places};

/// What to load.
pub struct Plan {
    /// Its directory.
    pub track: PathBuf,
    /// Of the track, if it has several.
    pub layout: Option<String>,
    /// The directory of all cars.
    pub cars: PathBuf,
    pub settings: Settings,
    /// Of the pictures, for now. The renderer can be resized later.
    pub format: vk::Format,
    pub extent: vk::Extent2D,
}

/// How the loader reaches the rest of the program. All of it is called in the loader's thread.
pub struct Outside {
    pub device: Box<dyn FnOnce() -> Result<Arc<Device>> + Send>,
    /// The game's latest state, if there is one yet. It says which cars to load.
    pub state: Box<dyn FnMut() -> Option<State> + Send>,
    pub log: Box<dyn Fn(&str) + Send>,
}

pub struct Loaded {
    pub renderer: SceneRenderer,
    /// Has all cars that were present in the end, apart from those that cannot be loaded.
    pub world: World,
}

pub enum News {
    /// The first one, unless it is `Failed`.
    World(Box<Loaded>),
    /// One that `Loader::want` asked for. `None` if it cannot be loaded.
    Car(Box<Look>, Option<Arc<CarModel>>),
    /// The last one.
    Failed(String),
}

/// Dropping it stops the thread soon, but does not wait for that.
pub struct Loader {
    news: Receiver<News>,
    wanted: Sender<Look>,
    stop: Arc<AtomicBool>,
}

impl Loader {
    pub fn start(plan: Plan, outside: Outside) -> Result<Self> {
        let (news, receiver) = channel();
        let (wanted, wishes) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let work = Work {
            state: outside.state,
            log: outside.log,
            stop: stop.clone(),
            news: news.clone(),
            wishes,
        };
        let device = outside.device;
        let run = move || {
            let result = catch_unwind(AssertUnwindSafe(|| work.run(&plan, device)));
            let error = match result {
                Ok(Ok(())) => return,
                Ok(Err(error)) => error.to_string(),
                Err(_) => "the loader has panicked".into(),
            };
            // Nobody listens if we were stopped.
            let _ = news.send(News::Failed(error));
        };
        std::thread::Builder::new()
            .name("acvk-loader".into())
            .spawn(run)?;
        Ok(Self {
            news: receiver,
            wanted,
            stop,
        })
    }

    /// What is done since the last call, one at a time.
    pub fn news(&self) -> Option<News> {
        match self.news.try_recv() {
            Ok(news) => Some(news),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(gone()),
        }
    }

    /// Waits for the next news.
    pub fn wait(&self) -> News {
        self.news.recv().unwrap_or_else(|_| gone())
    }

    /// Asks for a car once the world is there. The answer is `Car` or `Failed`.
    pub fn want(&self, look: Look) {
        // If the thread is gone, `news` says so.
        let _ = self.wanted.send(look);
    }
}

fn gone() -> News {
    News::Failed("the loader has ended".into())
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Work {
    state: Box<dyn FnMut() -> Option<State> + Send>,
    log: Box<dyn Fn(&str) + Send>,
    stop: Arc<AtomicBool>,
    news: Sender<News>,
    wishes: Receiver<Look>,
}

impl Work {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Logs the lines and takes them away.
    fn log(&self, lines: &mut Vec<String>) {
        lines.drain(..).for_each(|line| (self.log)(&line));
    }

    fn run(
        mut self,
        plan: &Plan,
        device: Box<dyn FnOnce() -> Result<Arc<Device>> + Send>,
    ) -> Result<()> {
        let start = Instant::now();
        let mut log = Vec::new();
        let device = device()?;
        for line in device.description() {
            (self.log)(&format!("vulkan: {line}"));
        }
        let mut renderer =
            SceneRenderer::with_settings(&device, plan.format, plan.extent, plan.settings)?;
        let layout = plan.layout.as_deref();
        let (track, lines) = Track::load(&mut renderer, &plan.track, layout)?;
        log.extend(lines);
        let places = reflection_places(&plan.track, layout);
        log.push(format!("track: {} places for reflections", places.len()));
        renderer.set_probes(&places)?;
        log.push(format!(
            "track loaded in {} ms",
            start.elapsed().as_millis()
        ));
        self.log(&mut log);

        let mut world = World::new(track);
        world.use_fonts(plan.cars.with_file_name("fonts"));
        let mut garage = Garage::new(&renderer, &plan.cars);
        let state = loop {
            if self.stopped() {
                return Ok(());
            }
            let Some(state) = (self.state)().filter(|s| s.cars.iter().any(|c| c.is_present()))
            else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            let mut missing = world.missing(&state);
            // Those with the same files one after the other. Which one comes first does not matter here.
            missing.sort_by_key(|look| look.id.as_str().map(String::from));
            let Some(look) = missing.first() else {
                break state;
            };
            world.add(*look, self.car(&mut garage, look));
        };
        garage.rest();
        let probes = plan.settings.probe_sides > 0;
        self.warm_up(&device, &mut renderer, &mut world, &state, probes)?;
        if self.stopped() {
            return Ok(());
        }
        (self.log)(&format!("loaded in {} ms", start.elapsed().as_millis()));
        let loaded = Loaded { renderer, world };
        let _ = self.news.send(News::World(Box::new(loaded)));
        drop(device);
        self.serve(&mut garage)
    }

    /// Draws some pictures that nobody sees. The first ones take long, as they compute the sky and make pipelines, and
    /// reflections need many. `probes`: whether there are such reflections.
    fn warm_up(
        &mut self,
        device: &Arc<Device>,
        renderer: &mut SceneRenderer,
        world: &mut World,
        state: &State,
        probes: bool,
    ) -> Result<()> {
        /// The rest of the reflections comes later, with the frames that are shown.
        const LONGEST: Duration = Duration::from_secs(2);
        let start = Instant::now();
        let desc = ImageDesc {
            format: renderer.format(),
            extent: renderer.extent(),
            usage: vk::ImageUsageFlags::COLOR_ATTACHMENT,
            ..Default::default()
        };
        let image = Image::new(device, &desc)?;
        let mut commands = Commands::new(device)?;
        let mut frames = 0;
        // All sides of what the car reflects and all mirrors have their turn within some frames.
        while !self.stopped()
            && (frames < 8 || probes && renderer.missing_probes() > 0 && start.elapsed() < LONGEST)
        {
            let state = (self.state)().unwrap_or_else(|| state.clone());
            if probes {
                renderer.catch_up(1);
            }
            commands.submit(|commands| world.record(renderer, commands, &image, &state, false))?;
            commands.wait()?;
            frames += 1;
        }
        Ok(())
    }

    /// Loads the cars that come later.
    fn serve(self, garage: &mut Garage) -> Result<()> {
        while !self.stopped() {
            let Ok(look) = self.wishes.recv_timeout(Duration::from_millis(200)) else {
                garage.rest();
                continue;
            };
            let model = self.car(garage, &look);
            let _ = self.news.send(News::Car(Box::new(look), model));
        }
        Ok(())
    }

    /// Mods may have broken files. One such car is no reason to do without the others.
    fn car(&self, garage: &mut Garage, look: &Look) -> Option<Arc<CarModel>> {
        let mut log = Vec::new();
        let model = catch_unwind(AssertUnwindSafe(|| garage.load(look, &mut log)));
        let model = model.unwrap_or_else(|_| Err("a panic".into()));
        self.log(&mut log);
        let name = |name: &Name| name.as_str().unwrap_or("?").to_string();
        let name = format!("{} {}", name(&look.id), name(&look.skin));
        let name = name.trim_end();
        let report = |error| (self.log)(&format!("car {name}: left out: {error}"));
        model.map_err(report).ok()
    }
}
