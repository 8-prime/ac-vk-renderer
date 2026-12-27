//! Renders a car, a track or both to a PNG file.
//!
//!     render out/car.png --car <directory> --skin <name> --eye 3,1.5,4 --target 0,0.6,0

use std::path::{Path, PathBuf};
use std::time::Instant;

use acvk_content::Result;
use acvk_content::lamps::CarLamps;
use acvk_content::models::Files;
use acvk_content::world::{LENSES, Track, lenses, reflection_places, shade_car};
use acvk_renderer::ash::vk;
use acvk_renderer::glam::{Mat4, Vec3};
use acvk_renderer::scene::{Camera, Lamps, Light, Sky, Wind};
use acvk_renderer::{
    Commands, Device, DeviceOptions, Image, ImageDesc, Instance, Model, Occlusion, Output,
    SceneRenderer, Settings,
};

fn vector(text: &str) -> Result<Vec3> {
    let numbers: std::result::Result<Vec<f32>, _> = text.split(',').map(str::parse).collect();
    <[f32; 3]>::try_from(numbers?)
        .map(Vec3::from)
        .map_err(|_| format!("{text} is not x,y,z").into())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let output = PathBuf::from(args.next().ok_or("no output file")?);
    let (mut car, mut track, mut skin) = (None, None, None);
    let mut layout: Option<String> = None;
    let (mut eye, mut target, mut at) = (Vec3::new(3., 1.5, 4.), Vec3::Y * 0.6, Vec3::ZERO);
    let (mut fov, mut heading, mut size) = (45.0_f32, 0.0_f32, (1280, 720));
    let mut light = Light::default();
    let mut probes = 4;
    let mut wetness = 0.0;
    let mut lit = String::new();
    let mut wind = Wind::default();
    let mut settings = Settings::default();
    while let Some(name) = args.next() {
        let value = args.next().ok_or_else(|| format!("{name} needs a value"))?;
        match &*name {
            "--car" => car = Some(value),
            "--skin" => skin = Some(value),
            "--track" => track = Some(value),
            // Of the track, if it has several.
            "--layout" => layout = Some(value),
            "--eye" => eye = vector(&value)?,
            "--target" => target = vector(&value)?,
            "--fov" => fov = value.parse()?,
            "--size" => {
                let (width, height) = value.split_once('x').ok_or("--size WIDTHxHEIGHT")?;
                size = (width.parse()?, height.parse()?);
            }
            // Where the car is, and how far it is turned to the left, in degrees.
            "--at" => at = vector(&value)?,
            "--heading" => heading = value.parse()?,
            "--sun" => light.sun_direction = vector(&value)?,
            "--haze" => {
                if let Sky::Real { haze, .. } = &mut light.sky {
                    *haze = value.parse()?;
                }
            }
            // From 0 to 1.
            "--clouds" => {
                if let Sky::Real { clouds, .. } = &mut light.sky {
                    *clouds = value.parse()?;
                }
            }
            "--exposure" => light.exposure = value.parse()?,
            // How many places near the camera reflections are captured from.
            "--probes" => probes = value.parse()?,
            "--occlusion" => {
                settings.occlusion = match &*value {
                    "off" => Occlusion::Off,
                    "fast" => Occlusion::Fast,
                    "fine" => Occlusion::Fine,
                    _ => return Err("--occlusion off, fast or fine".into()),
                }
            }
            // In seconds, for a wind of 5 m/s.
            "--time" => {
                wind = Wind {
                    velocity: Vec3::new(4.0, 0.0, 3.0),
                    time: value.parse()?,
                }
            }
            // Blends some frames.
            "--temporal" => settings.temporal = value.parse()?,
            "--leaf-size" => settings.leaf_size = value.parse()?,
            "--grass-reach" => settings.grass_reach = value.parse()?,
            // How many sides of the car's surroundings are captured per frame. 0 turns that off.
            "--car-sides" => settings.car_sides = value.parse()?,
            // Any of car,brake,track.
            "--lamps" => lit = value,
            // From 0 to 1.
            "--wet" => wetness = value.parse()?,
            "--screen-reflections" => settings.screen_reflections = value.parse()?,
            "--glow" => settings.glow = value.parse()?,
            "--mirrors" => settings.mirrors = value.parse()?,
            "--samples" => settings.samples = value.parse()?,
            "--shadow-size" => settings.shadow_size = value.parse()?,
            "--lod-error" => settings.lod_error = value.parse()?,
            "--occlusion-culling" => settings.occlusion_culling = value.parse()?,
            "--output" => {
                settings.output = match &*value {
                    "scene" => Output::Scene,
                    "normals" => Output::Normals,
                    _ => return Err("--output scene or normals".into()),
                }
            }
            _ => return Err(format!("unknown option {name}").into()),
        }
    }

    let device = Device::new(&DeviceOptions::default())?;
    let format = vk::Format::R8G8B8A8_UNORM;
    let extent = vk::Extent2D {
        width: size.0,
        height: size.1,
    };
    let mut renderer = SceneRenderer::with_settings(&device, format, extent, settings)?;
    let lit = |name| lit.split(',').any(|lit| lit == name);
    let load = |renderer: &SceneRenderer, directory: &str, files: Files| {
        let name = "car";
        let start = Instant::now();
        let (mut data, remarks) = files.model()?;
        for line in shade_car(Path::new(directory), &mut data) {
            println!("{line}");
        }
        for remark in remarks {
            println!("{name}: {remark}");
        }
        let model = Model::new(renderer, &data)?;
        let lamps = CarLamps::find(&data);
        println!(
            "{name}: {} meshes, {} triangles, {} textures, {:?}",
            data.meshes.len(),
            data.triangles(),
            data.textures.len(),
            start.elapsed()
        );
        Ok::<_, acvk_renderer::Error>((model, lamps))
    };
    let layout = layout.as_deref();
    let places = track
        .as_deref()
        .map(|t| reflection_places(Path::new(t), layout));
    let start = Instant::now();
    let track = track.map(|t| -> Result<Track> {
        let (track, log) = Track::load(&mut renderer, Path::new(&t), layout)?;
        println!("{}\n{:?}", log.join("\n"), start.elapsed());
        Ok(track)
    });
    let mut track = track.transpose()?;
    if let Some(track) = &mut track {
        track.look_from(eye);
    }
    let car = car.map(|c| load(&renderer, &c, Files::car(Path::new(&c), skin.as_deref())?));
    let (car, car_lamps) = car.transpose()?.unzip();
    let place = Mat4::from_translation(at) * Mat4::from_rotation_y(heading.to_radians());
    let instances = track.as_ref().map(|track| track.instances(lit("track")));
    let mut instances = instances.unwrap_or_default();
    let transforms = car.as_ref().map(Model::transforms).unwrap_or_default();
    instances.extend(car.as_ref().map(|model| Instance {
        model,
        root: place,
        transforms: &transforms,
        fixed: false,
        lenses: lenses(lit("car"), lit("brake")),
        show: Default::default(),
    }));

    let image = Image::new(
        &device,
        &ImageDesc {
            format,
            extent,
            usage: vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
            ..Default::default()
        },
    )?;
    if probes > 0 {
        renderer.set_probes(&places.unwrap_or_default())?;
        renderer.catch_up(probes);
    }
    renderer.set_wind(wind);
    renderer.set_wetness(wetness);
    let mut lamps = car_lamps.map_or(Vec::new(), |lamps| {
        lamps.lamps(&place, lit("car"), lit("brake"))
    });
    if let Some(track) = track.as_ref().filter(|_| lit("track")) {
        lamps.extend_from_slice(track.lamps());
    }
    renderer.set_lamps(Lamps {
        lamps,
        lenses: LENSES,
    });
    let camera = Camera::look_at(eye, target, fov.to_radians());
    let mut commands = Commands::new(&device)?;
    let start = Instant::now();
    for _ in 0..if settings.temporal { 24 } else { 1 } {
        commands.submit(|c| renderer.record(c, &image, &camera, &light, &instances, false))?;
        commands.wait()?;
    }
    println!("rendered in {:?}", start.elapsed());
    println!("{:#?}", renderer.statistics()?);

    let file = std::fs::File::create(&output)?;
    let mut encoder = png::Encoder::new(file, size.0, size.1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header()?.write_image_data(&image.read()?)?;
    Ok(())
}
