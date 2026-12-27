//! Loads made-up cars beside a running program, and looks at them from above.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

use acvk_content::Result;
use acvk_content::cars::look;
use acvk_content::loader::{Loaded, Loader, News, Outside, Plan};
use acvk_renderer::ash::vk;
use acvk_renderer::{Commands, Device, DeviceOptions, Image, ImageDesc, Settings};
use acvk_state::{Camera, Car, HEADLIGHTS, PRESENT, State};
use common::Writer;
use glam::{Mat4, Vec3};

const RED: [u8; 4] = [220, 10, 10, 255];
const GREEN: [u8; 4] = [10, 200, 10, 255];
const BLUE: [u8; 4] = [10, 10, 220, 255];
const GREY: [u8; 4] = [60, 60, 60, 255];

/// 4x4 pixels of 32 bits, and `padding` that nobody reads.
fn dds(color: [u8; 4], padding: usize) -> Vec<u8> {
    let mut words = [0_u32; 32];
    words[0] = u32::from_le_bytes(*b"DDS ");
    (words[3], words[4], words[7]) = (4, 4, 1);
    // With red, green, blue and alpha in this order.
    (words[20], words[22]) = (0x41, 32);
    words[23..27].copy_from_slice(&[0xff, 0xff00, 0xff_0000, 0xff00_0000]);
    let mut data: Vec<u8> = words.into_iter().flat_map(u32::to_le_bytes).collect();
    data.extend(color.repeat(16));
    data.resize(data.len() + padding, 0);
    data
}

/// Rectangles that look up, each in a node of its own: a name, the middle, half the width and half the length. All
/// have the texture `paint.dds`, which may be missing.
fn kn5(paint: Option<Vec<u8>>, parts: &[(&str, Vec3, f32, f32)]) -> Vec<u8> {
    let mut w = Writer::default();
    w.bytes(b"sc6969").u32(5);
    w.u32(paint.is_some().into());
    if let Some(paint) = paint {
        w.u32(1)
            .text("Paint.dds")
            .u32(paint.len() as u32)
            .bytes(&paint);
    }
    w.u32(1)
        .text("paint")
        .text("ksPerPixel")
        .bytes(&[0, 0])
        .u32(0);
    w.u32(1).text("ksDiffuse").floats(&[1.; 10]);
    w.u32(1).text("txDiffuse").u32(0).text("paint.dds");
    w.node(1, "root", parts.len() as u32).matrix(Vec3::ZERO);
    for (name, middle, x, z) in parts {
        w.node(1, name, 1).matrix(*middle);
        w.node(2, "mesh", 0).bytes(&[1, 1, 0]);
        w.u32(4);
        for (x, z) in [(-x, -z), (-x, *z), (*x, *z), (*x, -z)] {
            w.floats(&[x, 0., z, 0., 1., 0., 0.5, 0.5, 1., 0., 0.]);
        }
        w.u32(6);
        for i in [0_u16, 1, 2, 0, 2, 3] {
            w.bytes(&i.to_le_bytes());
        }
        w.u32(0).u32(0).floats(&[0., 0.]);
        w.floats(&[0., 0., 0., 1.]).bytes(&[1]);
    }
    w.0
}

/// A directory like AC's `content` with a grey field and two cars. `wide` is red or blue, 2 m wide, and 1 m wide in
/// its simpler model. `green` has only one model, with another name.
fn content(name: &str) -> PathBuf {
    static CACHE: Once = Once::new();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    // Before any thread of ours reads it, and all tests come through here.
    CACHE.call_once(|| unsafe { std::env::set_var("ACVK_CACHE", root.join("cache")) });
    let root = root.join(name);
    let write = |path: &str, data: Vec<u8>| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    };
    let body = |x| ("BODY", Vec3::Y, x, 2.);
    let wheel = |name, x| (name, Vec3::new(x, 0.3, 1.5), 0.2, 0.3);
    let field = [("FIELD", Vec3::ZERO, 300., 300.)];
    write("tracks/field/field.kn5", kn5(Some(dds(GREY, 0)), &field));
    let parts = [body(1.), wheel("WHEEL_LF", 1.5), wheel("WHEEL_RF", -1.5)];
    write("cars/wide/a.kn5", kn5(Some(dds(RED, 9000)), &parts));
    write("cars/wide/b.kn5", kn5(None, &[body(0.5)]));
    write("cars/wide/collider.kn5", vec![0; 20_000]);
    write("cars/wide/skins/blue/PAINT.dds", dds(BLUE, 0));
    write("cars/green/x.kn5", kn5(Some(dds(GREEN, 0)), &[body(1.)]));
    write("cars/broken/broken.kn5", vec![1, 2, 3]);
    std::fs::create_dir_all(root.join("cars/empty")).unwrap();
    root
}

fn car(root: &Path, name: &str, x: f32) -> Car {
    let (id, skin) = name.split_once('/').unwrap_or((name, ""));
    Car {
        flags: PRESENT,
        body: Mat4::from_translation(Vec3::X * x).to_cols_array(),
        look: look(&root.join("cars").join(id), Some(skin)).unwrap(),
        ..Car::EMPTY
    }
}

/// From above, with +x to the right and so many metres away.
fn state(cars: &[Car], height: f32) -> State {
    State {
        frame: 0,
        time: 0.,
        camera: Camera {
            eye: [0., height + 1., 0.],
            forward: [0., -1., 0.],
            up: [0., 0., -1.],
            fov: 0.98,
        },
        focused: Some(0),
        sun: [0.2, 1., 0.1],
        wetness: 0.,
        lights: 0,
        poses: Vec::new(),
        weather: None,
        cars: cars.to_vec(),
    }
}

const SIZE: u32 = 600;

struct Game {
    root: PathBuf,
    device: Arc<Device>,
    state: Arc<Mutex<Option<State>>>,
    lines: Arc<Mutex<Vec<String>>>,
}

impl Game {
    fn new(name: &str) -> Self {
        let options = DeviceOptions {
            validation: true,
            ..Default::default()
        };
        Self {
            root: content(name),
            device: Device::new(&options).unwrap(),
            state: Arc::default(),
            lines: Arc::default(),
        }
    }

    fn car(&self, name: &str, x: f32) -> Car {
        car(&self.root, name, x)
    }

    fn start(&self) -> Loader {
        let plan = Plan {
            layout: None,
            track: self.root.join("tracks/field"),
            cars: self.root.join("cars"),
            settings: Settings {
                shadow_size: 512,
                ..Default::default()
            },
            format: vk::Format::R8G8B8A8_UNORM,
            // The game changes it meanwhile.
            extent: vk::Extent2D {
                width: 64,
                height: 32,
            },
        };
        let (device, state) = (self.device.clone(), self.state.clone());
        let lines = self.lines.clone();
        let outside = Outside {
            device: Box::new(|| Ok(device)),
            state: Box::new(move || state.lock().unwrap().clone()),
            log: Box::new(move |line| lines.lock().unwrap().push(line.into())),
        };
        Loader::start(plan, outside).unwrap()
    }

    fn set(&self, state: &State) {
        *self.state.lock().unwrap() = Some(state.clone());
    }

    /// The row through the middle of the picture.
    fn row(&self, loaded: &mut Loaded, state: &State) -> Result<Vec<[u8; 3]>> {
        let extent = vk::Extent2D {
            width: SIZE,
            height: SIZE,
        };
        loaded.renderer.resize(extent)?;
        let usage = vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC;
        let desc = ImageDesc {
            format: loaded.renderer.format(),
            extent,
            usage,
            ..Default::default()
        };
        let image = Image::new(&self.device, &desc)?;
        let mut commands = Commands::new(&self.device)?;
        commands.submit(|c| {
            let Loaded { renderer, world } = loaded;
            world.record(renderer, c, &image, state, false)
        })?;
        commands.wait()?;
        let pixels = image.read()?;
        let row = pixels.chunks((SIZE * 4) as usize).nth(SIZE as usize / 2);
        Ok(row.unwrap().chunks(4).map(|p| [p[0], p[1], p[2]]).collect())
    }

    /// Everything else must have been dropped.
    fn finish(self) {
        // The threads of the loaders have the other references.
        let start = Instant::now();
        while Arc::strong_count(&self.device) > 1 {
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(10));
        }
        let messages = self.device.validation_messages();
        assert!(messages.is_empty(), "{messages:#?}");
    }
}

/// The colour at so many metres to the right: one of r, g and b, or `-`.
fn color(row: &[[u8; 3]], x: f32, height: f32) -> char {
    let scale = SIZE as f32 / 2. / 0.49_f32.tan() / height;
    let [r, g, b] = row[(SIZE as f32 / 2. + x * scale) as usize].map(f32::from);
    match () {
        () if r > 2. * g.max(b) => 'r',
        () if g > 2. * r.max(b) => 'g',
        () if b > 2. * r.max(g) => 'b',
        () => '-',
    }
}

fn world(loader: &Loader) -> Box<Loaded> {
    match loader.wait() {
        News::World(loaded) => loaded,
        News::Failed(error) => panic!("{error}"),
        News::Car(..) => panic!("a car before the world"),
    }
}

#[test]
fn all_cars_are_drawn_and_so_are_those_that_join() {
    let game = Game::new("join");
    let loader = game.start();
    std::thread::sleep(Duration::from_millis(100));
    assert!(loader.news().is_none(), "there is no state yet");
    let (red, blue) = (game.car("wide", 0.), game.car("wide/blue", 5.));
    let mut now = state(&[red, blue, Car::EMPTY], 15.);
    now.cars[1].flags |= HEADLIGHTS;
    game.set(&now);
    let mut loaded = world(&loader);
    assert!(loaded.world.missing(&now).is_empty());
    let mut colors = |state: &State| -> String {
        let row = game.row(&mut loaded, state).unwrap();
        [-5., 0., 5.].map(|x| color(&row, x, 15.)).iter().collect()
    };
    assert_eq!(colors(&now), "-rb");

    // Another one joins. Until it is loaded, nothing is in its place.
    now.cars[2] = game.car("green", -5.);
    assert_eq!(colors(&now), "-rb");
    loader.want(now.cars[2].look);
    let News::Car(look, model) = loader.wait() else {
        panic!("no car");
    };
    assert_eq!(*look, now.cars[2].look);
    loaded.world.add(*look, model);
    let mut colors = |state: &State| -> String {
        let row = game.row(&mut loaded, state).unwrap();
        [-5., 0., 5.].map(|x| color(&row, x, 15.)).iter().collect()
    };
    assert_eq!(colors(&now), "grb");

    // The camera goes to other cars, to none, and to one that is not there.
    for focused in [Some(2), Some(1), None, Some(9), Some(0)] {
        now.focused = focused;
        assert_eq!(colors(&now), "grb", "{focused:?}");
    }
    // The focused one leaves, and then all of them.
    now.cars[0].flags = 0;
    assert_eq!(colors(&now), "g-b");
    now.cars.clear();
    assert_eq!(colors(&now), "---");
    // Another car takes the place.
    now.cars = vec![game.car("wide/blue", 0.)];
    assert_eq!(colors(&now), "-b-");
    drop((loaded, loader));
    game.finish();
}

#[test]
fn far_cars_are_simpler_and_wheels_are_where_they_belong() {
    let game = Game::new("levels");
    let near = state(&[game.car("wide/blue", 0.)], 10.);
    game.set(&near);
    let loader = game.start();
    let mut loaded = world(&loader);
    let mut at = |state: &State, x: f32, height: f32| {
        color(&game.row(&mut loaded, state).unwrap(), x, height)
    };
    // The simpler model has only half the width. Its paint is in the other file.
    assert_eq!(at(&near, 0.8, 10.), 'b');
    let far = State {
        ..state(&near.cars, 50.)
    };
    assert_eq!((at(&far, 0.8, 50.), at(&far, 0., 50.)), ('-', 'b'));
    // With a long lens, the car is as large as from close by.
    let mut zoomed = far.clone();
    zoomed.camera.fov = 0.2;
    let scale = 0.1_f32.tan() / 0.49_f32.tan() * 50.;
    assert_eq!(at(&zoomed, 0.8, scale), 'b');

    // Seen from 1.5 m further ahead, where the wheels are.
    let mut wheels = near;
    wheels.camera.eye[2] = 1.5;
    assert_eq!((at(&wheels, 1.5, 10.), at(&wheels, 2.5, 10.)), ('b', '-'));
    let moved = Mat4::from_translation(Vec3::new(2.5, 0.3, 1.5));
    wheels.cars[0].wheels[0] = moved.to_cols_array();
    assert_eq!((at(&wheels, 1.5, 10.), at(&wheels, 2.5, 10.)), ('-', 'b'));
    assert_eq!(at(&wheels, -1.5, 10.), 'b', "the other one");
    drop((loaded, loader));
    game.finish();
}

#[test]
fn broken_cars_are_left_out() {
    let game = Game::new("failures");
    let bad = [
        ("broken", "invalid KN5"),
        ("empty", "no KN5 file"),
        ("nowhere", "nowhere"),
    ];
    // Also if the broken one is the player's.
    let mut cars: Vec<_> = bad.iter().map(|(name, _)| game.car(name, 0.)).collect();
    cars.push(game.car("green", 5.));
    let now = state(&cars, 15.);
    game.set(&now);
    let loader = game.start();
    let mut loaded = world(&loader);
    let lines = std::mem::take(&mut *game.lines.lock().unwrap());
    for (name, reason) in bad {
        let start = format!("car {name}: left out: ");
        let line = lines.iter().find(|line| line.starts_with(&start));
        assert!(line.is_some_and(|line| line.contains(reason)), "{lines:#?}");
    }
    assert!(loaded.world.missing(&now).is_empty(), "nobody tries again");
    let row = game.row(&mut loaded, &now).unwrap();
    assert_eq!([0., 5.].map(|x| color(&row, x, 15.)), ['-', 'g']);
    drop((loaded, loader));

    // A skin that is not there is no reason to do without the car.
    game.set(&state(&[game.car("green/none", 0.)], 15.));
    let loader = game.start();
    drop(world(&loader));
    let lines = game.lines.lock().unwrap().join("\n");
    assert!(lines.contains("no skin"), "{lines}");
    // One that joins later and is broken.
    loader.want(game.car("broken", 0.).look);
    assert!(matches!(loader.wait(), News::Car(_, None)));
    loader.want(game.car("wide", 0.).look);
    assert!(matches!(loader.wait(), News::Car(_, Some(_))));
    drop(loader);
    game.finish();
}

#[test]
fn the_loader_stops_when_nobody_waits_for_it() {
    let game = Game::new("stop");
    let loader = game.start();
    drop(loader);
    game.finish();
}
