//! Renders offscreen with the validation layer on, and compares pictures with references.
//! Also used by the tests of `acvk-content`.

use std::path::Path;
use std::sync::Arc;

use acvk_renderer::ash::vk;
use acvk_renderer::scene::{Camera, Light};
use acvk_renderer::{Commands, Device, DeviceOptions, Image, ImageDesc, Instance};
use acvk_renderer::{Result, SceneRenderer, Settings};

pub struct Offscreen {
    pub device: Arc<Device>,
    pub renderer: SceneRenderer,
    image: Image,
    commands: Commands,
}

#[allow(dead_code, reason = "each test uses some of these")]
impl Offscreen {
    pub fn new(width: u32, height: u32) -> Self {
        Self::with_settings(width, height, Settings::default())
    }

    pub fn with_settings(width: u32, height: u32, settings: Settings) -> Self {
        let device = Device::new(&DeviceOptions {
            validation: true,
            ..Default::default()
        });
        let device = device.expect("a Vulkan 1.3 device and the validation layer");
        let format = vk::Format::R8G8B8A8_UNORM;
        let extent = vk::Extent2D { width, height };
        let desc = ImageDesc {
            format,
            extent,
            usage: vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
            ..Default::default()
        };
        Self {
            renderer: SceneRenderer::with_settings(&device, format, extent, settings).unwrap(),
            image: Image::new(&device, &desc).unwrap(),
            commands: Commands::new(&device).unwrap(),
            device,
        }
    }

    pub fn render(&mut self, camera: &Camera, light: &Light, instances: &[Instance]) -> Picture {
        let Self {
            renderer,
            image,
            commands,
            ..
        } = self;
        commands
            .submit(|commands| renderer.record(commands, image, camera, light, instances, false))
            .unwrap();
        commands.wait().unwrap();
        Picture {
            width: image.extent.width,
            height: image.extent.height,
            pixels: image.read().unwrap(),
        }
    }

    /// Fails if the validation layer had anything to say, also about the clean-up.
    pub fn finish(self) {
        let device = self.device.clone();
        drop(self);
        let messages = device.validation_messages();
        assert!(messages.is_empty(), "{messages:#?}");
    }
}

/// RGBA, 8 bits each.
#[derive(Clone, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[allow(dead_code, reason = "each test uses some of these")]
impl Picture {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        let at = (y * self.width + x) as usize * 4;
        self.pixels[at..at + 3].try_into().unwrap()
    }

    pub fn brightness(&self, x: u32, y: u32) -> u32 {
        self.pixel(x, y).iter().map(|c| u32::from(*c)).sum::<u32>() / 3
    }

    pub fn save(&self, path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(path).unwrap();
        let mut encoder = png::Encoder::new(file, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&self.pixels).unwrap();
    }

    pub fn load(path: &Path) -> Result<Self> {
        let file = std::io::BufReader::new(std::fs::File::open(path)?);
        let mut reader = png::Decoder::new(file).read_info()?;
        let mut pixels = vec![
            0;
            reader
                .output_buffer_size()
                .ok_or("the image is too large")?
        ];
        let info = reader.next_frame(&mut pixels)?;
        assert_eq!(info.color_type, png::ColorType::Rgba);
        let (width, height) = (info.width, info.height);
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// The share of pixels where a channel differs by more than 12 of 255. A few are normal at
    /// edges, when the driver changes.
    pub fn difference(&self, other: &Self) -> f64 {
        if (self.width, self.height) != (other.width, other.height) {
            return 1.0;
        }
        let pairs = self.pixels.chunks(4).zip(other.pixels.chunks(4));
        let different = pairs.filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 12));
        different.count() as f64 / f64::from(self.width * self.height)
    }

    /// Compares with `<references>/<name>.png`. The picture is kept in `out/render/`. With
    /// `ACVK_BLESS=1` it becomes the new reference: look at it first.
    pub fn check(&self, references: &Path, name: &str) {
        let out = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../out/render"));
        let actual = out.join(format!("{name}.png"));
        self.save(&actual);
        let path = references.join(format!("{name}.png"));
        if std::env::var_os("ACVK_BLESS").is_some() {
            self.save(&path);
            return;
        }
        let reference = Self::load(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let difference = self.difference(&reference);
        assert!(
            difference < 0.005,
            "{:.2}% of {} differs from {}",
            difference * 100.0,
            actual.display(),
            path.display(),
        );
    }
}
