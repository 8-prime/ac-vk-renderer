//! Measures how much fine things flicker while the camera moves slowly past them.
//!
//!     shimmer out/shimmer --track <directory> --frames 24
//!
//! Each frame is compared with one of 64 samples per pixel. A constant difference does not flicker, so the
//! number for a view is how much the difference changes from one frame to the next, in steps of 255. The
//! pictures are saved too, for a video.

use std::path::{Path, PathBuf};

use acvk_content::Result;
use acvk_content::world::Track;
use acvk_renderer::ash::vk;
use acvk_renderer::glam::Vec3;
use acvk_renderer::scene::{Camera, Light, Wind};
use acvk_renderer::{
    Commands, Device, DeviceOptions, Image, ImageDesc, Instance, Occlusion, SceneRenderer, Settings,
};

/// Name, eye, target and field of view on Magione.
const VIEWS: [(&str, Vec3, Vec3, f32); 4] = [
    (
        "leaves",
        Vec3::new(76., 8., 40.),
        Vec3::new(91., 13., 48.),
        45.,
    ),
    (
        "fence",
        Vec3::new(138.5, 6.8, 240.),
        Vec3::new(133., 7.2, 254.),
        50.,
    ),
    (
        "wires",
        Vec3::new(57., 14., 62.),
        Vec3::new(50., 24., 120.),
        40.,
    ),
    (
        "grass",
        Vec3::new(87.9, 6.1, 76.4),
        Vec3::new(86., 5.2, 92.),
        45.,
    ),
];
/// Metres to the side per frame.
const STEP: f32 = 0.012;
/// Samples of the comparison along each side of a pixel, each with 4 of its own.
const FINER: u32 = 4;

struct Drawer {
    renderer: SceneRenderer,
    commands: Commands,
    image: Image,
}

impl Drawer {
    fn new(
        device: &std::sync::Arc<Device>,
        extent: vk::Extent2D,
        settings: Settings,
    ) -> Result<Self> {
        let format = vk::Format::R8G8B8A8_UNORM;
        let desc = ImageDesc {
            format,
            extent,
            usage: vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
            ..Default::default()
        };
        Ok(Self {
            renderer: SceneRenderer::with_settings(device, format, extent, settings)?,
            commands: Commands::new(device)?,
            image: Image::new(device, &desc)?,
        })
    }

    fn draw(&mut self, camera: &Camera, time: f32, instances: &[Instance]) -> Result<Vec<u8>> {
        self.renderer.set_wind(Wind {
            velocity: Vec3::new(2.4, 0.0, 1.6),
            time,
        });
        let light = Light::default();
        let Self {
            renderer,
            commands,
            image,
            ..
        } = self;
        commands.submit(|c| renderer.record(c, image, camera, &light, instances, false))?;
        commands.wait()?;
        image.read()
    }
}

fn save(path: &Path, extent: vk::Extent2D, pixels: &[u8]) -> Result<()> {
    let mut encoder = png::Encoder::new(std::fs::File::create(path)?, extent.width, extent.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header()?.write_image_data(pixels)?;
    Ok(())
}

fn load(path: &Path) -> Result<Vec<u8>> {
    let file = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut reader = png::Decoder::new(file).read_info()?;
    let size = reader.output_buffer_size().ok_or("too large")?;
    let mut pixels = vec![0; size];
    reader.next_frame(&mut pixels)?;
    Ok(pixels)
}

/// The mean of the light of blocks of pixels.
fn smaller(pixels: &[u8], extent: vk::Extent2D) -> Vec<u8> {
    let linear: Vec<f32> = (0..256)
        .map(|x| ((x as f32 / 255.0 + 0.055) / 1.055).powf(2.4))
        .collect();
    let (width, finer) = (extent.width as usize, FINER as usize);
    let mut result = Vec::with_capacity(pixels.len() / (finer * finer));
    for y in 0..extent.height as usize {
        for x in 0..width {
            for channel in 0..4 {
                let sum: f32 = (0..finer * finer)
                    .map(|i| {
                        let (x, y) = (x * finer + i % finer, y * finer + i / finer);
                        linear[pixels[(y * width * finer + x) * 4 + channel] as usize]
                    })
                    .sum();
                let mean = (sum / (finer * finer) as f32).powf(1.0 / 2.4) * 1.055 - 0.055;
                result.push((mean * 255.0).round() as u8);
            }
        }
    }
    result
}

/// How much the difference to the right picture changes.
fn flicker(before: [&[u8]; 2], after: [&[u8]; 2]) -> f64 {
    let error = |[found, right]: [&[u8]; 2], i: usize| f64::from(found[i]) - f64::from(right[i]);
    let colors = (0..after[0].len()).filter(|i| i % 4 != 3);
    let sum: f64 = colors
        .map(|i| (error(after, i) - error(before, i)).abs())
        .sum();
    sum / (after[0].len() / 4 * 3) as f64
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let output = PathBuf::from(args.next().ok_or("no output directory")?);
    let (mut track, mut frames, mut only, mut only_variants) = (None, 16, None, None);
    let mut extent = vk::Extent2D {
        width: 480,
        height: 270,
    };
    while let Some(name) = args.next() {
        let value = args.next().ok_or_else(|| format!("{name} needs a value"))?;
        match &*name {
            "--track" => track = Some(value),
            "--frames" => frames = value.parse()?,
            "--view" => only = Some(value),
            // Some of the names below, with commas.
            "--variants" => only_variants = Some(value),
            "--size" => {
                let (width, height) = value.split_once('x').ok_or("--size WIDTHxHEIGHT")?;
                (extent.width, extent.height) = (width.parse()?, height.parse()?);
            }
            _ => return Err(format!("unknown option {name}").into()),
        }
    }
    let track = track.ok_or("--track is missing")?;
    std::fs::create_dir_all(&output)?;
    let device = Device::new(&DeviceOptions::default())?;
    let normal = Settings::default();
    let variants = [
        ("msaa", normal),
        (
            "temporal",
            Settings {
                temporal: true,
                ..normal
            },
        ),
        (
            "without occlusion",
            Settings {
                occlusion: Occlusion::Off,
                ..normal
            },
        ),
        (
            "without msaa",
            Settings {
                samples: 1,
                ..normal
            },
        ),
    ];
    let variants = variants.into_iter().filter(|(name, _)| {
        let wanted = |wanted: &String| wanted.split(',').any(|w| w == *name);
        only_variants.as_ref().is_none_or(wanted)
    });
    let mut results = vec![Vec::new(); VIEWS.len()];
    // First the right pictures. Things have the same size in them, in parts of the picture.
    let mut right: Vec<Vec<Vec<u8>>> = Vec::new();
    let finer = FINER as f32;
    let right_settings = Settings {
        leaf_size: normal.leaf_size * finer,
        lod_error: normal.lod_error * finer,
        shadow_size: 8192,
        ..normal
    };
    let large = vk::Extent2D {
        width: extent.width * FINER,
        height: extent.height * FINER,
    };
    let all = std::iter::once(("right", right_settings, large));
    for (name, settings, size) in all.chain(variants.map(|(n, s)| (n, s, extent))) {
        let mut drawer = Drawer::new(&device, size, settings)?;
        let (track, _) = Track::load(&mut drawer.renderer, Path::new(&track), None)?;
        let instances = track.instances(false);
        for (view, (view_name, eye, target, fov)) in VIEWS.into_iter().enumerate() {
            let mut pictures = Vec::new();
            if only.as_ref().is_none_or(|only| only == view_name) {
                for frame in 0..frames {
                    let camera = Camera::look_at(eye, target, fov.to_radians());
                    let side = camera.forward.cross(Vec3::Y).normalize();
                    let camera = Camera {
                        eye: eye + side * STEP * frame as f32,
                        ..camera
                    };
                    let time = 5.0 + frame as f32 / 60.0;
                    let path = output.join(format!("{view_name}-{name}-{frame:03}.png"));
                    // The right pictures take the longest. They stay the same while only the settings change.
                    if name == "right" && path.exists() {
                        pictures.push(load(&path)?);
                        continue;
                    }
                    let pixels = drawer.draw(&camera, time, &instances)?;
                    let picture = if name == "right" {
                        smaller(&pixels, extent)
                    } else {
                        pixels
                    };
                    save(&path, extent, &picture)?;
                    pictures.push(picture);
                }
            }
            if name == "right" {
                right.push(pictures);
                continue;
            }
            // The first frames are left out, as some variants need them to start.
            let skip = frames / 3;
            let numbers: Vec<f64> = (skip + 1..pictures.len())
                .map(|i| {
                    let pair = |i: usize| [&*pictures[i], &*right[view][i]];
                    flicker(pair(i - 1), pair(i))
                })
                .collect();
            if !numbers.is_empty() {
                let mean = numbers.iter().sum::<f64>() / numbers.len() as f64;
                results[view].push(format!("{name} {mean:.2}"));
            }
        }
    }
    for ((name, ..), results) in VIEWS.iter().zip(results) {
        println!("{name}: {}", results.join(", "));
    }
    Ok(())
}
