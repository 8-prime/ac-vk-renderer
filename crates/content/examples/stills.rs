//! Renders many pictures of one track, which is loaded only once, just as the game would show them. With GPU times.
//!
//!     stills --ac <directory> --track ks_nordschleife --layout touristenfahrten --car abarth500 --out out/stills < views
//!
//! Each line of the input is one picture: its name, then settings, of which all may be left out:
//!
//!     forest at=1200 cam=chase sun=0.3,0.5,0.4 lights=car,track clouds=0.2 wet=1 frames=10 step=0.5
//!
//! `at` is the car's distance along AC's line, in metres. `cam` is `chase`, `cockpit`, `front`, which is where a car's nose
//! is, or a place relative to the car as x,y,z. `turn` turns the camera, in degrees. With `frames`, there are several
//! pictures, `step` metres apart.

use std::io::BufRead as _;
use std::path::{Path, PathBuf};

use acvk_content::Result;
use acvk_content::ai_line::AiLine;
use acvk_content::cars::look;
use acvk_content::world::{World, line_file};
use acvk_renderer::ash::vk;
use acvk_renderer::{Commands, Device, DeviceOptions, Image, ImageDesc, SceneRenderer, Settings};
use acvk_state::{BRAKE_LIGHTS, Camera, Car, HEADLIGHTS, PRESENT, State, TRACK_LIGHTS, Weather};
use glam::{Mat4, Quat, Vec3};

const FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;
/// AC's line is so far above the road.
const LINE_HEIGHT: f32 = 0.3;

fn vector(text: &str) -> Result<Vec3> {
    let numbers: std::result::Result<Vec<f32>, _> = text.split(',').map(str::parse).collect();
    <[f32; 3]>::try_from(numbers?)
        .map(Vec3::from)
        .map_err(|_| format!("{text} is not x,y,z").into())
}

fn main() -> Result<()> {
    let (mut ac, mut out) = (PathBuf::from("assets/ac"), PathBuf::from("out/stills"));
    let (mut track, mut layout, mut car) = ("magione".to_owned(), None, "abarth500".to_owned());
    let mut size = (1920, 1080);
    let mut probes = 6;
    let mut settings = Settings::default();
    let mut args = std::env::args().skip(1);
    while let Some(name) = args.next() {
        let value = args.next().ok_or_else(|| format!("{name} needs a value"))?;
        match &*name {
            "--ac" => ac = value.into(),
            "--out" => out = value.into(),
            "--track" => track = value,
            "--layout" => layout = Some(value),
            "--car" => car = value,
            "--size" => {
                let (width, height) = value.split_once('x').ok_or("--size WIDTHxHEIGHT")?;
                size = (width.parse()?, height.parse()?);
            }
            "--probes" => probes = value.parse()?,
            "--leaf-size" => settings.leaf_size = value.parse()?,
            "--shadow-size" => settings.shadow_size = value.parse()?,
            "--plant-size" => settings.plant_size = value.parse()?,
            "--grass-reach" => settings.grass_reach = value.parse()?,
            "--samples" => settings.samples = value.parse()?,
            "--temporal" => settings.temporal = value.parse()?,
            _ => return Err(format!("unknown option {name}").into()),
        }
    }
    std::fs::create_dir_all(&out)?;
    let content = ac.join("content");
    let directory = content.join("tracks").join(track);
    let layout = layout.as_deref();
    let line = AiLine::parse(&std::fs::read(line_file(&directory, layout))?)?;
    let device = Device::new(&DeviceOptions::default())?;
    let extent = vk::Extent2D {
        width: size.0,
        height: size.1,
    };
    let mut renderer = SceneRenderer::with_settings(&device, FORMAT, extent, settings)?;
    let look = look(&content.join("cars").join(&car), None)?;
    let (mut world, log) = World::load_all(
        &mut renderer,
        &directory,
        layout,
        &content.join("cars"),
        &[look],
    )?;
    eprintln!("{}\nline of {} m", log.join("\n"), line.length());
    let image = Image::new(
        &device,
        &ImageDesc {
            format: FORMAT,
            extent,
            usage: vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
            ..Default::default()
        },
    )?;
    let mut commands = Commands::new(&device)?;

    for text in std::io::stdin().lock().lines() {
        let text = text?;
        let mut words = text.split_whitespace();
        let Some(name) = words.next().filter(|name| !name.starts_with('#')) else {
            continue;
        };
        let (mut at, mut step, mut frames, mut turn, mut fov) = (0.0, 0.5, 1, 0.0_f32, 55.0_f32);
        let (mut cam, mut target) = (Vec3::new(0.0, 1.9, -5.5), Vec3::new(0.0, 0.9, 3.0));
        let (mut sun, mut lights, mut wetness) = (Vec3::new(-0.3, 0.6, 0.5), String::new(), 0.0);
        let mut clouds = 0.0;
        for word in words {
            let (key, value) = word.split_once('=').ok_or("key=value")?;
            match key {
                "at" => at = value.parse()?,
                "step" => step = value.parse()?,
                "frames" => frames = value.parse()?,
                "turn" => turn = value.parse()?,
                "fov" => fov = value.parse()?,
                "sun" => sun = vector(value)?,
                "lights" => lights = value.into(),
                "wet" => wetness = value.parse()?,
                "clouds" => clouds = value.parse()?,
                "cam" => {
                    (cam, target) = match value {
                        "chase" => (cam, target),
                        "cockpit" => (Vec3::new(0.33, 1.12, -0.25), Vec3::new(0.3, 1.0, 2.0)),
                        "front" => (Vec3::new(0.0, 0.8, 2.6), Vec3::new(0.0, 0.75, 12.0)),
                        place => {
                            let place = vector(place)?;
                            (place, place + Vec3::Z)
                        }
                    }
                }
                _ => return Err(format!("unknown setting {key}").into()),
            }
        }
        let on = |name: &str| lights.split(',').any(|light| light == name);
        for frame in 0..frames {
            let distance = at + frame as f32 * step;
            let ahead = line.at(distance + 4.0) - line.at(distance - 4.0);
            let body = Mat4::from_translation(line.at(distance) - Vec3::Y * LINE_HEIGHT)
                * Mat4::from_rotation_y(ahead.x.atan2(ahead.z));
            let way = Quat::from_rotation_y(turn.to_radians()) * (target - cam);
            let state = State {
                frame,
                time: 1.0 + frame as f32 / 60.0,
                camera: Camera {
                    eye: body.transform_point3(cam).to_array(),
                    forward: body.transform_vector3(way).to_array(),
                    up: [0.0, 1.0, 0.0],
                    fov: fov.to_radians(),
                },
                focused: Some(0),
                cars: vec![Car {
                    flags: PRESENT
                        | if on("car") { HEADLIGHTS } else { 0 }
                        | if on("brake") { BRAKE_LIGHTS } else { 0 },
                    body: body.to_cols_array(),
                    look,
                    ..Car::EMPTY
                }],
                sun: sun.to_array(),
                wetness,
                lights: if on("track") { TRACK_LIGHTS } else { 0 },
                poses: Vec::new(),
                weather: Some(Weather {
                    haze: 1.5e-4,
                    clouds,
                }),
            };
            let scene = world.view(&state);
            renderer.set_wind(scene.wind);
            renderer.set_wetness(scene.wetness);
            renderer.set_lamps(scene.lamps.clone());
            // The first frame of a place draws more, and with `temporal`, it takes some until the picture is done.
            for i in 0..if settings.temporal { 24 } else { 3 } {
                if i == 0 && frame == 0 {
                    renderer.catch_up(probes);
                }
                commands.submit(|c| {
                    let instances = &scene.instances;
                    renderer.record(c, &image, &scene.camera, &scene.light, instances, false)
                })?;
                commands.wait()?;
            }
            let mut passes: Vec<(&str, f64)> = Vec::new();
            for (name, time) in renderer.times()? {
                match passes.iter_mut().find(|(known, _)| *known == name) {
                    Some((_, sum)) => *sum += time,
                    None => passes.push((name, time)),
                }
            }
            let all: f64 = passes.iter().map(|(_, time)| time).sum();
            passes.sort_by(|a, b| b.1.total_cmp(&a.1));
            let most = passes.iter().take(5);
            let most: Vec<_> = most
                .map(|(name, time)| format!("{name} {time:.2}"))
                .collect();
            println!("{name} {frame}: {all:.2} ms, {}", most.join(", "));
            let file = match frames {
                1 => format!("{name}.png"),
                _ => format!("{name}-{frame:04}.png"),
            };
            save(&out.join(file), &image, size)?;
        }
    }
    Ok(())
}

fn save(path: &Path, image: &Image, size: (u32, u32)) -> Result<()> {
    let file = std::fs::File::create(path)?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), size.0, size.1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::Fast);
    encoder.write_header()?.write_image_data(&image.read()?)?;
    Ok(())
}
