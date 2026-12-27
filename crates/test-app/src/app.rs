//! The frame loop.

use std::error::Error;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use acvk_state::Writer;
use acvk_test_app::options::Options;
use acvk_test_app::{content, drive};

use crate::gpu::{Gpu, Image};
use crate::window::Window;

pub fn run(options: &Options) -> Result<(), Box<dyn Error>> {
    if let Some(dir) = &options.capture_dir {
        fs::create_dir_all(dir)?;
    }
    let window = Window::new(options.size)?;
    let mut gpu = Gpu::new(window.handle(), window.size())?;
    println!("adapter: {}", gpu.adapter_name()?);
    println!("dxvk: {}", if gpu.is_dxvk() { "yes" } else { "no" });

    let mut state = options.drive.then(Writer::new).transpose()?;
    let mut frame = 0;
    while options.frames != Some(frame) {
        if let Some(size) = options.resize_at(frame) {
            window.resize(size)?;
        }
        if !window.pump() {
            println!("window closed");
            return Ok(());
        }
        let size = window.size();
        if size.0 == 0 || size.1 == 0 {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        if size != gpu.size() {
            gpu.resize(size)?;
            println!("frame {frame}: resized to {}x{}", size.0, size.1);
        }

        if let Some(state) = &mut state {
            state.write(&acvk_state::State {
                sun: options.sun,
                wetness: options.wetness,
                lights: options.track_lights,
                poses: Vec::new(),
                weather: None,
                ..drive::state_with(frame, &options.cars, options.car_lights)
            });
        }
        let scene = content::scene(frame, size);
        gpu.draw_scene(&scene, options.direct, true)?;
        if !options.direct {
            gpu.draw_post();
        }
        if options.ui {
            gpu.draw_ui(&content::ui(frame, size))?;
        }
        if options.late_scene {
            gpu.draw_scene(&scene, true, false)?;
        }
        gpu.present(options.present1)?;

        if options.captures(frame)
            && let Some(dir) = &options.capture_dir
        {
            save_png(
                &dir.join(format!("frame-{frame:04}.png")),
                &gpu.read_presented()?,
            )?;
        }
        frame += 1;
    }
    println!("frames: {frame}");

    let end = Instant::now() + Duration::from_millis(options.hold_ms);
    while Instant::now() < end && window.pump() {
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn save_png(path: &Path, image: &Image) -> Result<(), Box<dyn Error>> {
    let file = std::io::BufWriter::new(fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, image.width, image.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&image.rgb)?;
    writer.finish()?;
    Ok(())
}
