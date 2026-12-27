//! Measures GPU times: a car drives parts of a lap, seen from fixed cameras. Prints a report, and
//! writes it to a file. Needs a directory with AC's files, but not AC itself.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use acvk_bench::report::{Run, compare};
use acvk_content::Result;
use acvk_content::ai_line::AiLine;
use acvk_content::cars::look;
use acvk_content::world::{View as Scene, World, line_file};
use acvk_renderer::ash::vk;
use acvk_renderer::{
    Commands, Device, DeviceOptions, Image, ImageDesc, Occlusion, SceneRenderer, Settings,
};
use acvk_state::{Camera, Car, HEADLIGHTS, Look, PRESENT, State, TRACK_LIGHTS};
use glam::{Mat4, Vec3};

const HELP: &str = "\
Measures the renderer's GPU times. All runs take about 5 minutes on a gaming PC, and a bit longer the first
time, when it bakes the light of the track. The runs that the target is about take 2: --runs normal,wet,night

    acvk-bench [options]

--ac DIRECTORY       where AC is installed. Default: Steam's usual place, or assets/ac
--track NAME         default: magione
--layout NAME        of the track, if it has several
--car NAMES          default: abarth500. With commas between several: the others take turns
--cars NUMBER        how many there are, each with another skin. The others are ahead of the first one and
                     behind it, in two rows. Default: 1
--size WIDTHxHEIGHT  default: 2560x1440
--frames NUMBER      for each camera and setting. Default: 1200
--runs NAMES         only these of the runs, with commas between them. Default: all of
RUNS--view NAME          only this camera: chase or cockpit. Default: both
--work YES-OR-NO     count how often shaders run instead of measuring times. That is the same on all
                     devices, so it also works without a GPU. Default: no
--pictures NUMBER    only save so many frames of the drive as pictures, without measuring
--temporal YES-OR-NO   blend each of these pictures with the earlier ones. Default: no
--night YES-OR-NO    save them at night, with all lamps on. Default: no
--wet NUMBER         how wet the track is in them, from 0 to 1. Default: 0
--reflections NUMBER  how many places along the track to capture them from. Default: all
--output FILE        default: acvk-bench.txt. Pictures of the scene are saved next to it. Please
                     look at them: times of a wrong picture are worth nothing";

/// Frames in flight, so that the GPU always has work and keeps its clock up.
const SLOTS: usize = 3;
/// Drawn before measuring, for the same reason.
const WARM_UP: usize = 120;
/// Frames between two jumps to another part of the track.
const PART: usize = 120;
/// The same if work is counted. The first frame after a jump draws more than usual, so only the others count.
const WORK_PART: usize = 2;
/// Metres per frame: 180 km/h at 120 frames per second.
const STEP: f32 = 50.0 / 120.0;
/// AC's line is so far above the road.
const LINE_HEIGHT: f32 = 0.3;

/// Of the track.
#[derive(Clone, Copy)]
struct Conditions {
    night: bool,
    wetness: f32,
}

impl Conditions {
    const DRY_DAY: Self = Self {
        night: false,
        wetness: 0.0,
    };
}

struct Options {
    ac: PathBuf,
    track: String,
    layout: Option<String>,
    /// Never empty.
    car: Vec<String>,
    cars: usize,
    size: (u32, u32),
    frames: usize,
    pictures: usize,
    temporal: bool,
    conditions: Conditions,
    reflections: usize,
    output: PathBuf,
    /// All if it is empty.
    runs: Vec<String>,
    views: Vec<View>,
    work: bool,
}

/// What can be measured: the name for `--runs`, that in the report, how it differs from the default settings, and
/// the state of the track.
type Variant = (&'static str, &'static str, fn(&mut Settings), Conditions);

const WET: Conditions = Conditions {
    night: false,
    wetness: 1.0,
};
const WET_NIGHT: Conditions = Conditions { night: true, ..WET };
const DRY: Conditions = Conditions::DRY_DAY;

const VARIANTS: &[Variant] = &[
    ("normal", "normal", |_| {}, DRY),
    ("wet", "wet", |_| {}, WET),
    ("night", "wet, at night with all lamps", |_| {}, WET_NIGHT),
    ("samples", "1 sample per pixel", |s| s.samples = 1, DRY),
    (
        "occlusion",
        "fine occlusion",
        |s| s.occlusion = Occlusion::Fine,
        DRY,
    ),
    (
        "leaves",
        "fewer and larger leaves and blades",
        |s| s.leaf_size = 6.5,
        DRY,
    ),
    (
        "temporal",
        "blended with earlier frames",
        |s| s.temporal = true,
        DRY,
    ),
    (
        "shadows",
        "shadow maps of half the size",
        |s| s.shadow_size /= 2,
        DRY,
    ),
    (
        "views",
        "no mirrors and live reflections",
        |s| (s.mirrors, s.car_sides) = (0, 0),
        DRY,
    ),
];

fn options() -> Result<Option<Options>> {
    let mut options = Options {
        ac: PathBuf::new(),
        track: "magione".into(),
        layout: None,
        car: vec!["abarth500".into()],
        cars: 1,
        size: (2560, 1440),
        frames: 1200,
        pictures: 0,
        temporal: false,
        conditions: Conditions::DRY_DAY,
        reflections: usize::MAX,
        output: "acvk-bench.txt".into(),
        runs: Vec::new(),
        views: vec![View::Chase, View::Cockpit],
        work: false,
    };
    let mut frames = None;
    let mut args = std::env::args().skip(1);
    while let Some(name) = args.next() {
        if matches!(&*name, "--help" | "-h") {
            let names = VARIANTS
                .iter()
                .map(|(name, title, ..)| format!("{:21}{name}: {title}\n", ""));
            println!("{}", HELP.replace("RUNS", &names.collect::<String>()));
            return Ok(None);
        }
        let value = args.next().ok_or_else(|| format!("{name} needs a value"))?;
        match &*name {
            "--ac" => options.ac = value.into(),
            "--track" => options.track = value,
            "--layout" => options.layout = Some(value),
            "--car" => options.car = value.split(',').map(Into::into).collect(),
            "--cars" => options.cars = value.parse::<usize>()?.clamp(1, acvk_state::MAX_CARS),
            "--size" => {
                let (width, height) = value.split_once('x').ok_or("--size WIDTHxHEIGHT")?;
                options.size = (width.parse()?, height.parse()?);
            }
            "--frames" => frames = Some(value.parse::<usize>()?.max(1)),
            "--runs" => {
                options.runs = value.split(',').map(Into::into).collect();
                let known = |run: &String| VARIANTS.iter().any(|(name, ..)| name == run);
                if let Some(run) = options.runs.iter().find(|run| !known(run)) {
                    return Err(format!("there is no run {run}. Try --help").into());
                }
            }
            "--view" => {
                options.views = match &*value {
                    "chase" => vec![View::Chase],
                    "cockpit" => vec![View::Cockpit],
                    _ => return Err("--view chase or cockpit".into()),
                }
            }
            "--work" => options.work = value == "yes",
            "--pictures" => options.pictures = value.parse()?,
            "--temporal" => options.temporal = value == "yes",
            "--night" => options.conditions.night = value == "yes",
            "--wet" => options.conditions.wetness = value.parse()?,
            "--reflections" => options.reflections = value.parse()?,
            "--output" => options.output = value.into(),
            _ => return Err(format!("unknown option {name}. Try --help").into()),
        }
    }
    options.frames = frames.unwrap_or(if options.work { 16 } else { 1200 });
    if options.ac.as_os_str().is_empty() {
        let usual = [
            r"C:\Program Files (x86)\Steam\steamapps\common\assettocorsa",
            "assets/ac",
        ];
        let found = usual
            .iter()
            .map(Path::new)
            .find(|p| p.join("content").is_dir());
        options.ac = found
            .ok_or("AC was not found. Say where it is with --ac DIRECTORY")?
            .into();
    }
    Ok(Some(options))
}

/// Where the camera is, relative to the car.
#[derive(Clone, Copy, PartialEq)]
enum View {
    Chase,
    Cockpit,
}

/// The state in a frame. Depends on nothing else, so that all runs draw the same.
fn state(
    looks: &[Look],
    line: &AiLine,
    conditions: Conditions,
    view: View,
    frame: usize,
    (frames, part): (usize, usize),
) -> State {
    let parts = frames.div_ceil(part);
    let start = line.length() * (frame / part) as f32 / parts as f32;
    let distance = start + (frame % part) as f32 * STEP;
    let on_line = |distance: f32| {
        let place = line.at(distance) - Vec3::Y * LINE_HEIGHT;
        let ahead = line.at(distance + 4.0) - line.at(distance - 4.0);
        let heading = ahead.x.atan2(ahead.z);
        Mat4::from_translation(place) * Mat4::from_rotation_y(heading)
    };
    let body = on_line(distance);
    let (eye, target, fov) = match view {
        View::Chase => (Vec3::new(0., 1.9, -5.5), Vec3::new(0., 0.9, 3.), 55_f32),
        // The driver sits on the left, which is +x.
        View::Cockpit => (Vec3::new(0.33, 1.12, -0.25), Vec3::new(0.3, 1., 2.), 60.),
    };
    let cars = looks.iter().enumerate().map(|(i, look)| {
        // 8 m apart: one ahead, one behind, the next one ahead of the first one and so on.
        let side = if i % 4 < 2 { 0.0 } else { 3.0 };
        let along = i.div_ceil(2) as f32 * if i % 2 == 1 { 8.0 } else { -8.0 };
        let body = match i {
            0 => body,
            _ => on_line(distance + along) * Mat4::from_translation(Vec3::X * side),
        };
        Car {
            flags: PRESENT | if conditions.night { HEADLIGHTS } else { 0 },
            body: body.to_cols_array(),
            look: *look,
            // The wheels are where the model has them.
            ..Car::EMPTY
        }
    });
    State {
        frame: frame as u32,
        time: frame as f32 / 60.0,
        camera: Camera {
            eye: body.transform_point3(eye).to_array(),
            forward: body.transform_vector3(target - eye).to_array(),
            up: [0., 1., 0.],
            fov: fov.to_radians(),
        },
        focused: Some(0),
        cars: cars.collect(),
        sun: if conditions.night {
            [0.3, -0.4, 0.5]
        } else {
            [0.0; 3]
        },
        wetness: conditions.wetness,
        lights: if conditions.night { TRACK_LIGHTS } else { 0 },
        poses: Vec::new(),
        weather: None,
    }
}

/// The cars take turns, and each one's skins do.
fn looks(cars: &Path, options: &Options) -> Result<Vec<Look>> {
    let looks = (0..options.cars).map(|i| {
        let names = &options.car;
        let car = cars.join(&names[i % names.len()]);
        let mut skins = Vec::new();
        for entry in std::fs::read_dir(car.join("skins")).into_iter().flatten() {
            skins.push(entry?.file_name().to_string_lossy().into_owned());
        }
        skins.sort();
        // The first car has the paint in its model, as before there were others.
        let turn = (i / names.len()).checked_rem(skins.len()).filter(|_| i > 0);
        look(&car, turn.map(|turn| &*skins[turn]))
    });
    looks.collect()
}

fn set_conditions(renderer: &mut SceneRenderer, scene: &Scene) {
    renderer.set_wind(scene.wind);
    renderer.set_wetness(scene.wetness);
    renderer.set_lamps(scene.lamps.clone());
}

struct Bench {
    device: std::sync::Arc<Device>,
    extent: vk::Extent2D,
    line: AiLine,
    looks: Vec<Look>,
    frames: usize,
    conditions: Conditions,
    work: bool,
}

impl Bench {
    /// How many frames there are, and in each part.
    fn path(&self) -> (usize, usize) {
        (self.frames, if self.work { WORK_PART } else { PART })
    }

    fn run(&self, renderer: &mut SceneRenderer, world: &mut World, view: View) -> Result<Run> {
        let mut slots = Vec::new();
        for _ in 0..SLOTS {
            let image = self.image()?;
            slots.push((Commands::new(&self.device)?, image));
        }
        let mut run = Run::default();
        let mut start = Instant::now();
        let warm_up = if self.work { WORK_PART } else { WARM_UP };
        let total = warm_up + self.frames;
        for i in 0..total + SLOTS {
            let (commands, image) = &mut slots[i % SLOTS];
            commands.wait()?;
            // The frame that was in this slot is done now.
            if let Some(done) = i.checked_sub(SLOTS) {
                let age = (i.min(total) - 1 - done) as u32;
                let counts = !self.work || (done - warm_up.min(done)) % WORK_PART > 0;
                if done >= warm_up && counts {
                    run.add_work(renderer.work_of(age)?);
                    run.add(renderer.times_of(age)?, &renderer.statistics_of(age)?);
                }
            }
            if i == warm_up {
                start = Instant::now();
            }
            if i >= total {
                continue;
            }
            // The warm-up shows the last part of the path.
            let frame = (i + self.frames * warm_up - warm_up) % self.frames;
            let state = state(
                &self.looks,
                &self.line,
                self.conditions,
                view,
                frame,
                self.path(),
            );
            let recording = Instant::now();
            let scene = world.view(&state);
            set_conditions(renderer, &scene);
            commands.submit(|c| {
                let instances = &scene.instances;
                renderer.record(c, image, &scene.camera, &scene.light, instances, false)
            })?;
            if i >= warm_up {
                run.cpu += recording.elapsed();
            }
        }
        run.wall = start.elapsed();
        Ok(run)
    }

    /// Captures reflections at the places along the track before anything is measured, as that is
    /// done once when a game starts. Returns how many there are, and the GPU's time for each.
    fn capture(
        &self,
        renderer: &mut SceneRenderer,
        world: &mut World,
        most: usize,
    ) -> Result<(usize, f64)> {
        let image = self.image()?;
        let mut commands = Commands::new(&self.device)?;
        let count = renderer.missing_probes().min(most);
        let state = state(
            &self.looks,
            &self.line,
            self.conditions,
            View::Chase,
            0,
            self.path(),
        );
        let scene = world.view(&state);
        let mut time = 0.0;
        for _ in 0..count {
            renderer.catch_up(1);
            set_conditions(renderer, &scene);
            commands.submit(|c| {
                let instances = &scene.instances;
                renderer.record(c, &image, &scene.camera, &scene.light, instances, false)
            })?;
            commands.wait()?;
            let times = renderer.times()?;
            let of_all = times.iter().filter(|(name, _)| *name == "reflections");
            time += of_all.map(|(_, time)| time).sum::<f64>();
        }
        Ok((count, time / count.max(1) as f64))
    }

    /// Draws one frame of the path and saves it.
    fn save_picture(
        &self,
        renderer: &mut SceneRenderer,
        world: &mut World,
        view: View,
        frame: usize,
        path: &Path,
    ) -> Result<()> {
        let image = self.image()?;
        let mut commands = Commands::new(&self.device)?;
        let state = state(
            &self.looks,
            &self.line,
            self.conditions,
            view,
            frame,
            self.path(),
        );
        let scene = world.view(&state);
        set_conditions(renderer, &scene);
        commands.submit(|c| {
            let instances = &scene.instances;
            renderer.record(c, &image, &scene.camera, &scene.light, instances, false)
        })?;
        commands.wait()?;
        let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut encoder = png::Encoder::new(file, self.extent.width, self.extent.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.write_header()?.write_image_data(&image.read()?)?;
        Ok(())
    }

    fn image(&self) -> Result<Image> {
        let desc = ImageDesc {
            format: FORMAT,
            extent: self.extent,
            usage: vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
            ..Default::default()
        };
        Image::new(&self.device, &desc)
    }
}

const FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;

fn main() -> Result<()> {
    let Some(options) = options()? else {
        return Ok(());
    };
    let content = options.ac.join("content");
    let track = content.join("tracks").join(&options.track);
    let cars = content.join("cars");
    let layout = options.layout.as_deref();
    let path = line_file(&track, layout);
    let line = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let line = AiLine::parse(&line).map_err(|e| format!("{}: {e}", path.display()))?;
    let device = Device::new(&DeviceOptions {
        count_work: options.work,
        ..Default::default()
    })?;
    let (width, height) = options.size;
    let mut bench = Bench {
        conditions: options.conditions,
        extent: vk::Extent2D { width, height },
        frames: options.frames,
        work: options.work,
        line,
        looks: looks(&cars, &options)?,
        device,
    };

    let mut report = String::new();
    writeln!(report, "acvk-bench {}", env!("CARGO_PKG_VERSION"))?;
    for line in bench.device.description() {
        writeln!(report, "{line}")?;
    }
    writeln!(
        report,
        "{} {} on {} {}, {width}x{height}, {} frames per run",
        options.cars,
        options.car.join(" "),
        options.track,
        layout.unwrap_or_default(),
        options.frames
    )?;
    print!("{report}");

    // The benchmark captures them itself.
    let normal = Settings {
        probe_sides: 0,
        ..Settings::default()
    };
    if options.pictures > 0 {
        let settings = Settings {
            temporal: options.temporal,
            ..normal
        };
        let mut renderer =
            SceneRenderer::with_settings(&bench.device, FORMAT, bench.extent, settings)?;
        let (mut world, _) = World::load_all(&mut renderer, &track, layout, &cars, &bench.looks)?;
        bench.capture(&mut renderer, &mut world, options.reflections)?;
        for frame in 0..options.pictures {
            let path = options.output.with_extension(format!("{frame:04}.png"));
            bench.save_picture(&mut renderer, &mut world, View::Chase, frame, &path)?;
        }
        return Ok(());
    }
    let mut totals = Vec::new();
    let runs = &options.runs;
    let wanted = |name: &str| runs.is_empty() || runs.iter().any(|run| run == name);
    for (_, name, change, conditions) in VARIANTS.iter().filter(|(name, ..)| wanted(name)) {
        let mut settings = normal;
        change(&mut settings);
        bench.conditions = *conditions;
        println!("running: {name}");
        let start = Instant::now();
        let mut renderer =
            SceneRenderer::with_settings(&bench.device, FORMAT, bench.extent, settings)?;
        let (mut world, log) = World::load_all(&mut renderer, &track, layout, &cars, &bench.looks)?;
        if totals.is_empty() {
            for line in log {
                writeln!(report, "{line}")?;
            }
            let time = Duration::from_millis(start.elapsed().as_millis() as u64);
            writeln!(report, "loaded in {time:?}")?;
        }
        let (count, time) = bench.capture(&mut renderer, &mut world, options.reflections)?;
        if totals.is_empty() {
            writeln!(
                report,
                "reflections captured at {count} places, {time:.2} ms of GPU time each"
            )?;
        }
        let first = totals.is_empty();
        for &view in &options.views {
            let view_name = match view {
                View::Chase => "chase",
                View::Cockpit => "cockpit",
            };
            if first {
                let path = options.output.with_extension(format!("{view_name}.png"));
                bench.save_picture(&mut renderer, &mut world, view, 0, &path)?;
            }
            let run = bench.run(&mut renderer, &mut world, view)?;
            write!(report, "\n== {name}, {view_name} camera\n{run}")?;
            totals.push((format!("{name}, {view_name}"), run.total()));
        }
    }
    write!(report, "\n== total GPU time in ms\n{}", compare(&totals))?;
    println!("\n{report}");
    std::fs::write(&options.output, &report)
        .map_err(|e| format!("{}: {e}", options.output.display()))?;
    println!("written to {}", options.output.display());
    Ok(())
}
